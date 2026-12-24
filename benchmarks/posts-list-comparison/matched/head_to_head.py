"""Compare Laravel Rust and Larust with matched fresh SQLite responses."""
import argparse
import json
import os
from pathlib import Path
import sqlite3
import sys
import time

from run import ROWS, TransportError, binary, measure, request, server
from verify import mixed, peak_memory, related

APPS = ("larust", "laravel")
ENDPOINTS = ("posts", "shared-json", "lookup", "count", "page", "related", "mixed", "ping")
POINT_CONTROLS = {"first": "first-sqlx", "exists": "exists-sqlx-model"}
PAGE_ROWS = 100_000
PAGE_USERS = 1_000


def validate_list(app, endpoint):
    with server(app) as (url, db):
        url += endpoint
        expected = [dict(row) for row in ROWS]
        assert request(url)[0] == expected, app
        expected[0]["title"] = 'Test "quotes", Unicode \u4e16\u754c, and a newline\n'
        conn = sqlite3.connect(db)
        try:
            with conn:
                conn.execute("UPDATE posts SET title = ? WHERE id = 1", (expected[0]["title"],))
            assert request(url)[0] == expected, app
            with conn:
                conn.execute("DELETE FROM posts")
            assert request(url)[0] == [], app
        finally:
            conn.close()


def validate_count(app, include_sqlx_control):
    with server(app) as (url, db):
        endpoints = ["count"]
        if app == "larust" and include_sqlx_control:
            endpoints.append("count-sqlx")
        for endpoint in endpoints:
            assert request(url + endpoint) == (len(ROWS), len(str(len(ROWS)))), (app, endpoint)
        conn = sqlite3.connect(db)
        try:
            with conn:
                conn.execute("DELETE FROM posts")
            for endpoint in endpoints:
                assert request(url + endpoint) == (0, 1), (app, endpoint)
        finally:
            conn.close()


def validate_point_reads(app, cases, include_sqlx_control):
    expected = {"first": ROWS[:1], "exists": True}
    after_delete = {"first": [], "exists": False}
    with server(app) as (url, db):
        endpoints = [(case, case) for case in cases]
        if app == "larust" and include_sqlx_control:
            endpoints.extend((case, POINT_CONTROLS[case]) for case in cases)
        for case, endpoint in endpoints:
            data, size = request(url + endpoint)
            assert data == expected[case] and type(data) is type(expected[case]), (app, endpoint)
            if case == "exists":
                assert size == 4, (app, endpoint)
        conn = sqlite3.connect(db)
        try:
            with conn:
                conn.execute("UPDATE posts SET title = 'updated' WHERE id = 1")
            if "first" in cases:
                updated = [dict(ROWS[0], title="updated")]
                for case, endpoint in endpoints:
                    if case == "first":
                        assert request(url + endpoint)[0] == updated, (app, endpoint)
            with conn:
                conn.execute("DELETE FROM posts WHERE id = 1")
            for case, endpoint in endpoints:
                data, _ = request(url + endpoint)
                assert data == after_delete[case] and type(data) is type(after_delete[case]), (app, endpoint)
        finally:
            conn.close()


def run_case(app, case, seconds):
    memory = {}

    def capture(proc):
        memory.update(peak_memory(proc))

    if case == "mixed":
        rows = list(mixed(app, seconds, on_exit=capture))
    elif case == "related":
        rows = [related(app, seconds, on_exit=capture)]
    elif case == "page-indexed":
        seed = [dict(id=i + 1, user_id=i % PAGE_USERS + 1, title=f"Bench post {i}",
                     content=f"<p>Benchmark seed content for post {i}.</p>")
                for i in range(PAGE_ROWS)]
        rows = [measure(app, case, 50, seconds, endpoint="page", seed=seed, index_page=True,
                        expected=seed[::PAGE_USERS][:25], on_exit=capture)]
    elif case == "create":
        rows = [measure(app, case, 5, seconds, endpoint="posts", on_exit=capture)]
    elif case == "create-returning":
        rows = [measure(app, case, 5, seconds, endpoint="posts",
                        write_endpoint=case, on_exit=capture)]
    elif case == "create-batch":
        rows = [measure(app, case, 5, seconds, endpoint="posts",
                        write_endpoint=case, batch_size=50, on_exit=capture)]
    else:
        expected = {"lookup": ROWS[:1], "count": len(ROWS), "count-sqlx": len(ROWS),
                    "first": ROWS[:1], "first-sqlx": ROWS[:1],
                    "exists": True, "exists-sqlx-model": True}.get(case)
        rows = [measure(app, case, 50, seconds, endpoint=case, expected=expected, on_exit=capture)]
    for row in rows:
        row.update(memory)
        row["framework"] = "laravel" if app == "laravel5" else app
        row["binary_bytes"] = binary(app).stat().st_size
        if case in ("posts", "shared-json", "query-json"):
            assert row["sample_bytes"] == 10_177, (app, case, row["sample_bytes"])
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--seconds", type=int, default=5)
    parser.add_argument("--cases", nargs="+",
                        choices=(*ENDPOINTS, *POINT_CONTROLS,
                                 "page-indexed", "create", "create-returning", "create-batch", "query-json"),
                        default=ENDPOINTS)
    parser.add_argument("--verify-only", action="store_true")
    parser.add_argument("--count-control", action="store_true",
                        help="include Larust's explicit SQLx count alongside the default counts")
    parser.add_argument("--point-control", action="store_true",
                        help="include Larust's explicit SQLx model lookup for first and exists")
    parser.add_argument("--larust-baseline", action="store_true",
                        help="include a saved bench-larust-baseline executable on matching cases")
    parser.add_argument("--laravel-single-writer", action="store_true",
                        help="also time Laravel Rust with one pooled connection for standalone inserts")
    parser.add_argument("--matched-pools", action="store_true",
                        help="limit Laravel Rust to five pooled connections for older runs")
    parser.add_argument("--transport-retries", type=int, default=2)
    args = parser.parse_args()
    if not __debug__ or args.rounds < 1 or args.seconds < 1 or args.transport_retries < 0:
        parser.error("enable assertions, use positive rounds and seconds, and nonnegative retries")
    os.environ["BENCH_READERS"] = "5"
    applications = ("larust", "laravel5") if args.matched_pools else APPS
    if args.larust_baseline and not binary("larust-baseline").is_file():
        parser.error("--larust-baseline requires a saved bench-larust-baseline executable")
    if "posts" in args.cases:
        for app in (*applications, "larust-baseline") if args.larust_baseline else applications:
            validate_list(app, "posts")
    if "query-json" in args.cases:
        validate_list("larust", "query-json")
    if "shared-json" in args.cases or args.verify_only:
        for app in applications:
            validate_list(app, "shared-json")
    if "count" in args.cases or args.verify_only:
        for app in applications:
            validate_count(app, args.count_control)
    point_cases = [case for case in POINT_CONTROLS if case in args.cases]
    if point_cases:
        for app in applications:
            validate_point_reads(app, point_cases, args.point_control)
    if args.verify_only:
        return

    with args.output.open("x", encoding="utf-8") as out:
        for round_index in range(args.rounds):
            apps = applications if round_index % 2 == 0 else applications[::-1]
            for case in args.cases:
                if case in ("query-json", "create-returning", "create-batch"):
                    trials = [("larust", case)]
                else:
                    trials = [(app, case) for app in apps]
                    if case == "create" and args.laravel_single_writer:
                        trials.append(("laravel1", case))
                    if args.larust_baseline:
                        baseline = ("larust-baseline", case)
                        trials = [*trials, baseline] if round_index % 2 == 0 else [baseline, *trials]
                if (case == "count" and args.count_control) or (case in POINT_CONTROLS and args.point_control):
                    control = ("larust", "count-sqlx" if case == "count" else POINT_CONTROLS[case])
                    trials = [*trials, control] if round_index % 2 == 0 else [control, *trials]
                for app, endpoint in trials:
                    for attempt in range(args.transport_retries + 1):
                        try:
                            rows = run_case(app, endpoint, args.seconds)
                            break
                        except TransportError as error:
                            if attempt == args.transport_retries:
                                raise
                            print(f"Retrying {app} {endpoint} after {error}", file=sys.stderr, flush=True)
                            time.sleep(2)
                    for row in rows:
                        row["round"] = round_index + 1
                        row["transport_retries"] = attempt
                        row["platform"] = sys.platform
                        print(json.dumps(row), file=out, flush=True)
                        print(row["round"], row["framework"], row["case"],
                              round(row["http_200_per_second"]), row["oha"]["statusCodeDistribution"], flush=True)


if __name__ == "__main__":
    main()
