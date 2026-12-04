#!/usr/bin/env python3
"""Seeds a SQLite `posts` table with 101 identical rows for the lean
`GET /posts` comparison in this directory's README.md. Both sides already
have exactly one user (id=1) from their own default seeder, which is the
only foreign key `posts.user_id` needs.

Usage:
    python seed_posts.py <path-to-database.sqlite> --schema larust
    python seed_posts.py <path-to-database.sqlite> --schema laravel-rust

`--schema larust` inserts into the demo app's actual posts table shape
(id, user_id, title, content - no timestamp columns). `--schema
laravel-rust` additionally sets created_at/updated_at, matching this
directory's own posts migration.
"""

import argparse
import datetime
import sqlite3

ROW_COUNT = 101


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("database", help="path to database.sqlite")
    parser.add_argument("--schema", choices=["larust", "laravel-rust"], required=True)
    args = parser.parse_args()

    con = sqlite3.connect(args.database)
    cur = con.cursor()
    cur.execute("SELECT count(*) FROM posts;")
    (existing,) = cur.fetchone()

    if args.schema == "larust":
        for i in range(existing, ROW_COUNT):
            cur.execute(
                "INSERT INTO posts (user_id, title, content) VALUES (1, ?, ?)",
                (f"Bench post {i}", f"<p>Benchmark seed content for post {i}.</p>"),
            )
    else:
        now = datetime.datetime.now(datetime.timezone.utc).isoformat(
            sep=" ", timespec="seconds"
        )
        for i in range(existing, ROW_COUNT):
            cur.execute(
                "INSERT INTO posts (user_id, title, content, created_at, updated_at) "
                "VALUES (1, ?, ?, ?, ?)",
                (
                    f"Bench post {i}",
                    f"<p>Benchmark seed content for post {i}.</p>",
                    now,
                    now,
                ),
            )

    con.commit()
    cur.execute("SELECT count(*) FROM posts;")
    print(f"post count -> {cur.fetchone()[0]}")
    con.close()


if __name__ == "__main__":
    main()
