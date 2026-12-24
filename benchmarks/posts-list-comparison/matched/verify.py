"""Repeat matched SQLite reads and a concurrent page/insert workload."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys

from run import ROWS, POST, assert_no_transport_errors, server, load, measure, request


def mixed(app, seconds, *, on_exit=None):
    with server(app, on_exit=on_exit) as (url, db):
        page = url + 'page'
        posts = url + 'posts'
        expected, size = request(page)
        assert expected == ROWS[:25]
        assert request(posts, POST)[0] == dict(id=102, **POST)
        warm = load(page, 45, count=500)
        assert_no_transport_errors(warm)
        assert warm['statusCodeDistribution'] == {'200': 500}
        with ThreadPoolExecutor(max_workers=2) as executor:
            read = executor.submit(load, page, 45, duration=seconds)
            write = executor.submit(load, posts, 5, write=True, duration=seconds)
            reads, writes = read.result(), write.result()
        assert request(page) == (expected, size)
        with sqlite3.connect(db) as conn:
            total = conn.execute("SELECT COUNT(*) FROM posts").fetchone()[0]
            created = conn.execute("SELECT COUNT(*) FROM posts WHERE user_id=:user_id AND "
                                   "title=:title AND content=:content", POST).fetchone()[0]
        conn.close()
        writes_ok = writes["statusCodeDistribution"].get("200", 0)
        assert writes_ok, writes
        assert total == len(ROWS) + created and created >= 1 + writes_ok
        assert reads['summary']['totalData'] == reads['statusCodeDistribution']['200'] * size
        assert_no_transport_errors(reads)
        assert set(reads['statusCodeDistribution']) == {'200'}
        if not writes['errorDistribution'] and set(writes['statusCodeDistribution']) == {'200'}:
            assert created == 1 + writes_ok
        for case, clients, result in [('mixed-page', 45, reads), ('mixed-create', 5, writes)]:
            yield dict(framework=app, case=case, clients=clients, seconds=seconds,
                       db_rows=total, inserted=created-1, oha=result,
                       http_200_per_second=result['statusCodeDistribution']['200']/result['summary']['total'])


def related(app, seconds, *, on_exit=None):
    users = [dict(id=i, name=f"Bench user {i}") for i in range(1, 21)]
    posts = [dict(post, user_id=i % len(users) + 1) for i, post in enumerate(ROWS)]
    expected = [dict(post, user=users[post["user_id"] - 1]) for post in posts]
    with server(app, seed=posts, users=users, on_exit=on_exit) as (url, _):
        target = url + "posts-with-users"
        assert request(url + "ping")[0] == {"ok": True}
        rows, size = request(target)
        expected_size = len(json.dumps(expected, separators=(",", ":")))
        assert rows == expected and size == expected_size, (app, size, rows[:1])
        warm = load(target, 50, count=500)
        assert_no_transport_errors(warm)
        assert warm["statusCodeDistribution"] == {"200": 500}
        result = load(target, 50, duration=seconds)
        codes = result["statusCodeDistribution"]
        assert_no_transport_errors(result)
        assert set(codes) == {"200"}
        assert result["summary"]["totalData"] == codes["200"] * size
        assert request(target) == (expected, size)
        return dict(framework=app, case="related", clients=50, seconds=seconds,
                    sample_bytes=size, oha=result,
                    http_200_per_second=codes["200"] / result["summary"]["total"])


def peak_memory(process):
    # Capture the server's lifetime peak after the load generator has finished.
    if os.name == "nt":
        cmd = f"(Get-Process -Id {process.pid}).PeakWorkingSet64"
        size = int(subprocess.check_output(
            ["powershell.exe", "-NoProfile", "-Command", cmd], timeout=15))
        return {"peak_working_set_bytes": size}
    if sys.platform.startswith("linux"):
        status = Path(f"/proc/{process.pid}/status").read_text()
        peak = next(line for line in status.splitlines() if line.startswith("VmHWM:"))
        return {"peak_working_set_bytes": int(peak.split()[1]) * 1024}
    return {}


def by_size(app, seconds, count):
    seed = [dict(id=i+1, user_id=1, title=f"Bench post {i}",
                 content=f"<p>Benchmark seed content for post {i}.</p>")
            for i in range(count)]
    memory = {}

    def record_peak(proc):
        memory.update(peak_memory(proc))

    row = measure(app, f"list-{count}", 50, seconds, seed=seed, on_exit=record_peak)
    return dict(row, **memory)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--rounds", type=int, default=4)
    parser.add_argument("--seconds", type=int, default=10)
    parser.add_argument("--default-pools", action="store_true",
                        help="use each framework's default SQLite connection settings")
    scenario = parser.add_mutually_exclusive_group()
    scenario.add_argument("--related", action="store_true")
    scenario.add_argument("--sizes", action="store_true")
    parser.add_argument("--smoke", action="store_true")
    args = parser.parse_args()
    if not __debug__:
        parser.error("validation requires assertions")
    if args.default_pools:
        os.environ.pop("BENCH_READERS", None)
    else:
        os.environ["BENCH_READERS"] = "5"
    if args.related:
        cases = ["related"]
    elif args.sizes:
        cases = [1, 25, 101, 1000]
    else:
        cases = ["list", "page", "mixed"]
    with args.output.open("x", encoding="utf8") as output:
        for i in range(1 if args.smoke else args.rounds):
            for case in cases:
                apps = ['larust', 'laravel' if args.default_pools else 'laravel5']
                if i % 2:
                    apps.reverse()
                for app in apps:
                    seconds = 1 if args.smoke else args.seconds
                    if args.sizes:
                        rows = [by_size(app, seconds, case)]
                    elif case == 'related':
                        rows = [related(app, seconds)]
                    elif case == 'mixed':
                        rows = mixed(app, seconds)
                    else:
                        rows = [measure(app, case, 50, seconds,
                                        endpoint='page' if case == 'page' else 'posts')]
                    for row in rows:
                        row.update(round=i+1)
                        print(json.dumps(row), file=output, flush=True)
                        print(i+1, app, row['case'], round(row['http_200_per_second']),
                              row['oha']['statusCodeDistribution'], flush=True)


if __name__ == '__main__':
    main()
