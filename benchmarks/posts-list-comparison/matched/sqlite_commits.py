"""Measure SQLite write transaction costs without HTTP or an ORM."""

import argparse
from contextlib import closing
from pathlib import Path
import sqlite3
from statistics import median
import tempfile
from time import perf_counter


def measure(directory, mode, rows_per_commit, readback, row_count):
    with tempfile.TemporaryDirectory(dir=directory) as work, closing(
        sqlite3.connect(Path(work) / "commits.sqlite", isolation_level=None)
    ) as conn:
        journal = conn.execute("PRAGMA journal_mode = WAL").fetchone()[0]
        conn.execute(f"PRAGMA synchronous = {mode}")
        synchronous = conn.execute("PRAGMA synchronous").fetchone()[0]
        assert journal == "wal" and synchronous == {"FULL": 2, "NORMAL": 1}[mode]
        conn.execute(
            "CREATE TABLE posts (id INTEGER PRIMARY KEY AUTOINCREMENT, "
            "user_id INTEGER NOT NULL, title TEXT NOT NULL, content TEXT NOT NULL)"
        )
        sql = "INSERT INTO posts (user_id, title, content) VALUES (?, ?, ?)"
        post = (1, "Benchmark post", "<p>Test content.</p>")
        batch = [post] * rows_per_commit

        started = perf_counter()
        if readback == "select":
            for _ in range(row_count):
                rowid = conn.execute(sql, post).lastrowid
                saved = conn.execute("SELECT * FROM posts WHERE id = ?", (rowid,)).fetchone()
                assert saved == (rowid, *post)
        elif readback == "returning":
            for rowid in range(1, row_count + 1):
                saved = conn.execute(sql + " RETURNING *", post).fetchall()
                assert saved == [(rowid, *post)]
        elif rows_per_commit == 1:
            conn.executemany(sql, [post] * row_count)
        else:
            for _ in range(row_count // rows_per_commit):
                conn.execute("BEGIN")
                conn.executemany(sql, batch)
                conn.execute("COMMIT")
        elapsed = perf_counter() - started
        assert conn.execute("SELECT count(*) FROM posts").fetchone()[0] == row_count
        return row_count / elapsed


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--directory", type=Path, default=Path(tempfile.gettempdir()))
    parser.add_argument("--rows", type=int, default=1200)
    parser.add_argument("--rounds", type=int, default=3)
    args = parser.parse_args()
    if not __debug__ or args.rows < 50 or args.rows % 50 or args.rounds < 1:
        parser.error("enable assertions, pass a positive multiple of 50 rows, and at least one round")

    cases = (
        ("FULL", 1, "none"),
        ("FULL", 1, "select"),
        ("FULL", 1, "returning"),
        ("FULL", 5, "none"),
        ("FULL", 10, "none"),
        ("FULL", 50, "none"),
        ("NORMAL", 1, "none"),
    )
    rates = {case: [] for case in cases}
    print(f"SQLite {sqlite3.sqlite_version}, {args.directory.resolve()}", flush=True)
    for index in range(args.rounds):
        for case in cases if index % 2 == 0 else reversed(cases):
            rates[case].append(measure(args.directory, *case, args.rows))
    print("synchronous rows/commit readback median rows/s min max")
    for case, samples in rates.items():
        print(*case, *(round(rate) for rate in (median(samples), min(samples), max(samples))))


if __name__ == "__main__":
    main()
