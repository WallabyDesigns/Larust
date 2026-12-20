"""Run the read-probe fixture, alternating the order of each round."""
import argparse
import json
import os
from pathlib import Path

from run import binary, measure

CASES = {
    "orm": ("posts", 5, 50),
    "typed": ("typed", 5, 50),
    "any1": ("generic", 1, 50),
    "any2": ("generic", 2, 50),
    "any5": ("generic", 5, 50),
    "direct5": ("custom", 5, 50),
    "buffer256": ("custom", 5, 256),
    "deferred": ("deferred", 5, 50),
}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--rounds", type=int, default=4)
    parser.add_argument("--seconds", type=int, default=5)
    parser.add_argument("--cases", nargs="+", choices=CASES, default=list(CASES))
    parser.add_argument("--clients", type=int, default=50)
    variants = parser.add_mutually_exclusive_group()
    variants.add_argument("--engines", action="store_true")
    variants.add_argument("--memstatus", action="store_true")
    variants.add_argument("--tune", action="store_true",
                          help="test Larust routes with SQLite memory accounting disabled")
    variants.add_argument("--both-off", action="store_true",
                          help="compare both frameworks with SQLite memory accounting disabled")
    args = parser.parse_args()
    if not __debug__:
        parser.error("validation requires Python assertions")
    apps = ["larust"]
    if args.tune:
        apps = ["memoff"]
        assert b"DEFAULT_MEMSTATUS=0" in binary("memoff").read_bytes()
    if args.both_off:
        if args.cases != ["orm"]:
            parser.error("--both-off requires --cases orm")
        apps = ["memoff", "laravel-off"]
        for app in apps:
            assert b"DEFAULT_MEMSTATUS=0" in binary(app).read_bytes()
    if args.engines or args.memstatus:
        apps = ["stock", "updated" if args.engines else "memoff"]
        for app in apps:
            version = b"3.54.1" if app == "updated" else b"3.46.0"
            data = binary(app).read_bytes()
            assert version in data
            assert (b"DEFAULT_MEMSTATUS=0" in data) == (app == "memoff")
    with args.output.open("x", encoding="utf-8") as output:
        for r in range(args.rounds):
            for name in (args.cases if r % 2 == 0 else reversed(args.cases)):
                endpoint, readers, buffer = CASES[name]
                os.environ.update(PROBE_READERS=str(readers), PROBE_BUFFER=str(buffer))
                for app in (apps if r % 2 == 0 else reversed(apps)):
                    row = measure(app, name, args.clients, args.seconds, endpoint=endpoint)
                    assert row["sample_bytes"] == 10177
                    if app == "laravel-off":
                        row["framework"] = "laravel5"
                    row.update(round=r+1, readers=readers, buffer=buffer)
                    print(json.dumps(row), file=output, flush=True)
                    print(r+1, app, name, round(row["http_200_per_second"], 1),
                          row["oha"]["metrics"]["latency_ms"]["p99"], flush=True)


if __name__ == "__main__":
    main()
