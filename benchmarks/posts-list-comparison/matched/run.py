"""Run only against private loopback servers and freshly created databases."""
import argparse
import json
import os
from pathlib import Path
import socket
import sqlite3
import subprocess
import tempfile
import time
import urllib.request
from contextlib import contextmanager

ROOT = Path(__file__).resolve().parent
EXE = ".exe" if os.name == "nt" else ""
POST = dict(user_id=1, title="Benchmark post", content="<p>Test content.</p>")
ROWS = [dict(id=i + 1, user_id=1, title=f"Bench post {i}",
             content=f"<p>Benchmark seed content for post {i}.</p>") for i in range(101)]


def binary(app):
    if app in ("stock", "updated", "memoff", "laravel-off"):
        return ROOT / "larust/target/engine-test" / (app + EXE)
    if app in ("larust-group-commit", "larust-adaptive-commit"):
        app = "larust"
    if app == "larust-group-baseline":
        app = "larust-baseline"
    if app in ("laravel1", "laravel5"):
        app = "laravel"
    if app == "demo":
        return ROOT.parents[2] / "target/release" / ("demo" + EXE)
    target = os.environ.get("BENCH_TARGET_DIR")
    target_dir = Path(target).resolve() if target else ROOT / app / "target"
    return target_dir / "release" / ("bench-" + app + EXE)


@contextmanager
def server(app, *, database=None, seed=ROWS, users=(), index_page=False,
           group_commit=False, on_exit=None):
    with tempfile.TemporaryDirectory(dir=os.getenv("BENCH_DB_PARENT")) as directory:
        work = Path(directory)
        db = work / "database/database.sqlite"
        db.parent.mkdir()
        with sqlite3.connect(db) as conn:
            conn.execute("PRAGMA journal_mode=WAL")
            conn.execute("CREATE TABLE posts (id INTEGER PRIMARY KEY AUTOINCREMENT, "
                         "user_id INTEGER NOT NULL, title TEXT NOT NULL, content TEXT NOT NULL)")
            if not database:
                conn.executemany("INSERT INTO posts VALUES (:id,:user_id,:title,:content)", seed)
                if users:
                    conn.execute("CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL)")
                    conn.executemany("INSERT INTO users VALUES (:id,:name)", users)
                if index_page:
                    conn.execute("CREATE INDEX posts_user_id_id ON posts (user_id, id)")
                    plan = conn.execute("EXPLAIN QUERY PLAN SELECT * FROM posts "
                                        "WHERE user_id = ? ORDER BY id LIMIT 25", (1,)).fetchall()
                    assert any("SEARCH" in step[-1] and "posts_user_id_id" in step[-1] for step in plan), plan
        conn.close()
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        env = dict(os.environ, APP_PORT=str(port), APP_URL=f"http://127.0.0.1:{port}", APP_ENV="production", APP_DEBUG="false",
                   LARUST_APP_ROOT=directory, APP_NAME="Bench", SESSION_DRIVER="file",
                   DB_CONNECTION="sqlite", DB_DATABASE="database/database.sqlite",
                   DATABASE_URL="sqlite://database/database.sqlite", RUST_LOG="error",
                   LOG_LEVEL="error", APP_KEY="base64:" + "A"*43 + "=")
        env.pop("BENCH_CONNECTIONS", None)
        env.pop("BENCH_DATABASE", None)
        env["DB_SQLITE_GROUP_COMMIT"] = "adaptive" if group_commit == "adaptive" else (
            "true" if group_commit else "false"
        )
        env["DB_MYSQL_GROUP_COMMIT"] = {
            "larust-group-commit": "true",
            "larust-group-baseline": "true",
            "larust-adaptive-commit": "adaptive",
        }.get(app, "false")
        if database:
            env["BENCH_DATABASE"] = database
        env["DB_SQLITE_READERS"] = os.getenv("BENCH_READERS", "5")
        if app in ("laravel1", "laravel5"):
            env["BENCH_CONNECTIONS"] = app[-1]
        if app == "laravel-off":
            env["BENCH_CONNECTIONS"] = "5"
        url = f"http://127.0.0.1:{port}/api/"
        with (work / "log").open("wb") as log:
            proc = subprocess.Popen([binary(app)], cwd=work, env=env, stdout=log, stderr=log)
            try:
                for _ in range(600):
                    if proc.poll() is not None:
                        raise RuntimeError("server quit")
                    try:
                        with socket.create_connection(("127.0.0.1", port), timeout=.2):
                            break
                    except OSError:
                        time.sleep(.05)
                else:
                    raise RuntimeError("startup timed out")
                yield url, db
                if on_exit:
                    on_exit(proc)
            except BaseException:
                log_tail = (work / "log").read_text(errors="replace")[-1800:]
                if database:
                    log_tail = log_tail.replace(database.split("@")[0].split(":")[-1], "***")
                print(log_tail)
                raise
            finally:
                proc.kill()
                proc.wait()


def request(url, body=None):
    req = urllib.request.Request(url, data=json.dumps(body).encode() if body else None,
                                 headers={"Content-Type": "application/json", "Accept": "application/json"})
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with opener.open(req, timeout=10) as response:
        data = response.read()
        assert response.status == 200 and "application/json" in response.headers["Content-Type"]
        return json.loads(data), len(data)


class TransportError(RuntimeError):
    """The load generator saw a connection or transport failure."""


def assert_no_transport_errors(result):
    if result["errorDistribution"]:
        raise TransportError(result["errorDistribution"])


def load(url, clients, write=False, duration=0, count=0, body=POST):
    cmd = [os.environ.get("BENCH_OHA", "oha"), "--no-tui", "--output-format", "json", "--disable-compression",
           "-r", "0", "-t", "12s", "-H", "Accept: application/json", "-c", str(clients)]
    cmd += ["-n", str(count)] if count else ["-z", f"{duration}s", "-w"]
    if write:
        cmd += ["-m", "POST", "-T", "application/json", "-d", json.dumps(body)]
    return json.loads(subprocess.check_output(cmd + [url], timeout=duration + 45))

def measure(app, case, clients, seconds, *, endpoint=None, seed=ROWS, index_page=False,
            on_exit=None, expected=None, write_endpoint=None, batch_size=1, group_commit=False):
    with server(app, seed=seed, index_page=index_page, group_commit=group_commit,
                on_exit=on_exit) as (url, db):
        target = url + (endpoint or ("ping" if case == "ping" else "posts"))
        write = case == "create" or write_endpoint is not None
        if expected is None:
            expected = {"ok": True} if case == "ping" else seed
            if endpoint == "page":
                expected = seed[:25]
        data, size = request(target)
        assert data == expected, (app, case, str(data)[:250])
        body = [POST] * batch_size if batch_size > 1 else POST
        warm_count = 50 if write else 500
        if write:
            target = url + (write_endpoint or "posts")
            data, size = request(target, body)
            saved = [dict(id=len(seed) + index + 1, **POST) for index in range(batch_size)]
            assert data == (saved if batch_size > 1 else saved[0]), data
        warm = load(target, clients, write, count=warm_count, body=body)
        assert warm["statusCodeDistribution"] == {"200": warm_count}, warm
        assert_no_transport_errors(warm)
        result = load(target, clients, write, duration=seconds, body=body)
        codes = result["statusCodeDistribution"]
        ok = codes.get("200", 0)
        if not ok:
            raise RuntimeError(result)
        with sqlite3.connect(db) as conn:
            total = conn.execute("SELECT COUNT(*) FROM posts").fetchone()[0]
            created = conn.execute("SELECT COUNT(*) FROM posts WHERE user_id=:user_id AND "
                                   "title=:title AND content=:content", POST).fetchone()[0]
            journal = conn.execute("PRAGMA journal_mode").fetchone()[0]
        conn.close()
        if write:
            untimed = (warm_count + 1) * batch_size
            assert created == total - len(seed) and created >= untimed + ok * batch_size, (created, total, ok)
            if not result["errorDistribution"] and set(codes) == {"200"}:
                assert created == untimed + ok * batch_size
        else:
            assert total == len(seed), (total, len(seed))
            assert_no_transport_errors(result)
            assert request(target) == (expected, size)
            assert result["summary"]["totalData"] == ok * size and set(codes) == {"200"}, codes
        assert journal == "wal", journal
        return dict(framework=app, case=case, clients=clients, seconds=seconds,
                    binary_bytes=binary(app).stat().st_size, sample_bytes=size,
                    db_rows=total, journal=journal, inserted=created - untimed if write else 0,
                    rows_per_request=batch_size if write else 0,
                    http_200_per_second=ok/result["summary"]["total"], oha=result)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--rounds", type=int, default=4)
    parser.add_argument("--smoke", action="store_true")
    parser.add_argument("--demo", action="store_true", help="probe the existing demo for rate limiting")
    parser.add_argument("--read-pool", action="store_true", help="compare five read connections per app")
    args = parser.parse_args()
    if not __debug__:
        parser.error("validation requires Python assertions")
    with args.output.open("x", encoding="utf-8") as output:
        if args.demo:
            with server("demo") as (url, db):
                result = load(url + "posts", 50, duration=15)
                json.dump(result, output, indent=2)
                print(result["statusCodeDistribution"], result["summary"])
            return
        cases = [("list", 50, 15), ("create", 50, 15), ("list", 1, 5),
                 ("create", 1, 5), ("ping", 50, 4)]
        if args.read_pool:
            cases = [("list", 50, 10)]
        for r in range(1 if args.smoke else args.rounds):
            for case, clients, seconds in cases:
                apps = ["larust", "laravel5" if args.read_pool else "laravel"]
                if case == "create" and clients == 50:
                    apps.append("laravel1")
                if r % 2:
                    apps.reverse()
                for app in apps:
                    row = measure(app, case, clients, 1 if args.smoke else seconds)
                    row["round"] = r + 1
                    print(json.dumps(row), file=output, flush=True)
                    print(r+1, app, case, clients, round(row["http_200_per_second"], 1),
                          row["oha"]["statusCodeDistribution"], row["oha"]["errorDistribution"],
                          row["oha"]["metrics"]["latency_ms"], flush=True)


if __name__ == "__main__":
    main()
