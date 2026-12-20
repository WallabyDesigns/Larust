"""Compare SQLite read paths, HTTP controls, and mixed reads and writes."""
import argparse
import json
import os
from pathlib import Path
import sqlite3

from run import ROWS, measure, request, server
from verify import mixed, peak_memory

ENDPOINTS = [
    "posts", "typed", "sqlx-orm", "sqlite-json", "worker-rows", "worker-json", "worker-borrowed",
    "encoded-json", "cached-json", "ping", "decoded", "query-json",
    "lookup", "lookup-decoded", "lookup-sqlx", "first", "count",
    "page",
]
LIVE_ENDPOINTS = [
    "posts", "typed", "sqlx-orm", "sqlite-json", "worker-rows", "worker-json", "worker-borrowed",
    "decoded", "query-json", "lookup", "lookup-decoded", "lookup-sqlx", "first", "count",
]

def expected_response(endpoint, rows):
    if endpoint.startswith("lookup") or endpoint == "first":
        return rows[:1]
    if endpoint == "count":
        return len(rows)
    if endpoint == "page":
        return rows[:25]
    if endpoint == "ping":
        return {"ok": True}
    return rows


def verify_freshness():
    with server("larust") as (url, db):
        for endpoint in LIVE_ENDPOINTS:
            assert request(url + endpoint)[0] == expected_response(endpoint, ROWS), endpoint
        changed = [dict(row) for row in ROWS]
        changed[0]["title"] = 'A quote " and a newline\n followed by \u4e16\u754c'
        conn = sqlite3.connect(db)
        try:
            with conn:
                conn.execute("UPDATE posts SET title=? WHERE id=?", (changed[0]["title"], 1))
            for endpoint in LIVE_ENDPOINTS:
                assert request(url + endpoint)[0] == expected_response(endpoint, changed), endpoint
            with conn:
                conn.execute("DELETE FROM posts")
            for endpoint in LIVE_ENDPOINTS:
                assert request(url + endpoint)[0] == expected_response(endpoint, []), endpoint
        finally:
            conn.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--seconds", type=int, default=4)
    parser.add_argument("--clients", type=int, default=50)
    parser.add_argument("--readers", type=int, default=5)
    parser.add_argument("--rows", type=int, default=len(ROWS), choices=[1, 25, 101])
    parser.add_argument("--endpoints", nargs="+", choices=ENDPOINTS + ["mixed"], default=ENDPOINTS)
    parser.add_argument("--memory", action="store_true", help="record the server's peak resident memory when supported")
    parser.add_argument("--verify-only", action="store_true")
    args = parser.parse_args()
    if not __debug__:
        parser.error("validation requires assertions")
    if min(args.rounds, args.seconds, args.clients, args.readers) < 1 or args.readers > 32:
        parser.error("counts must be positive and readers at most 32")
    if "mixed" in args.endpoints and (args.rows != len(ROWS) or args.clients != 50):
        parser.error("the mixed workload uses 101 seed rows and 50 clients")
    os.environ.update(BENCH_READERS=str(args.readers), PROBE_READERS=str(args.readers), PROBE_BUFFER="128")
    verify_freshness()
    if args.verify_only:
        return
    with args.output.open("x", encoding="utf-8") as out:
        for index in range(args.rounds):
            endpoints = args.endpoints if index % 2 == 0 else reversed(args.endpoints)
            for endpoint in endpoints:
                memory = {}
                def capture(process):
                    memory.update(peak_memory(process))

                on_exit = capture if args.memory else None
                if endpoint == "mixed":
                    results = list(mixed("larust", args.seconds, on_exit=on_exit))
                else:
                    seed = ROWS[:args.rows]
                    results = [measure(
                        "larust", endpoint, args.clients, args.seconds,
                        endpoint=endpoint, seed=seed, on_exit=on_exit,
                        expected=expected_response(endpoint, seed),
                    )]
                for result in results:
                    result.update(round=index + 1, readers=args.readers, **memory)
                    print(json.dumps(result), file=out, flush=True)
                    print(index + 1, result["case"], round(result["http_200_per_second"]), flush=True)


if __name__ == "__main__":
    main()
