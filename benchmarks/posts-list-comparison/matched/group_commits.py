"""Compare one-row HTTP inserts with SQLite group commits enabled and disabled."""

import argparse
import json
from pathlib import Path
import sys

from run import measure
from verify import peak_memory


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--seconds", type=int, default=5)
    parser.add_argument("--clients", type=int, nargs="+", default=[1, 5, 50])
    parser.add_argument("--laravel", action="store_true", help="include Laravel Rust's default ORM")
    parser.add_argument("--adaptive", action="store_true", help="include Larust's adaptive mode")
    args = parser.parse_args()
    if not __debug__ or min(args.rounds, args.seconds, *args.clients) < 1:
        parser.error("enable assertions and pass positive rounds, seconds, and client counts")

    variants = [("larust", False), ("larust", True)]
    if args.laravel:
        variants.insert(1, ("laravel", False))
    if args.adaptive:
        variants.append(("larust", "adaptive"))

    with args.output.open("x", encoding="utf-8") as out:
        for round_no in range(1, args.rounds + 1):
            order = variants if round_no % 2 else list(reversed(variants))
            for clients in args.clients:
                for app, enabled in order:
                    memory = {}
                    row = measure(app, "create", clients, args.seconds,
                                  endpoint="posts", group_commit=enabled,
                                  on_exit=lambda process: memory.update(peak_memory(process)))
                    case = {False: "autocommit", True: "group-commit", "adaptive": "adaptive"}[enabled]
                    row.update(memory, round=round_no, platform=sys.platform, case=case)
                    print(json.dumps(row), file=out, flush=True)
                    print(round_no, clients, app, row["case"], round(row["http_200_per_second"]),
                          row["oha"]["statusCodeDistribution"], flush=True)


if __name__ == "__main__":
    main()
