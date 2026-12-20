"""Compare upgraded Larust to Laravel Rust and check the SQLite reader limit."""
import argparse
import json
import os
from pathlib import Path
from run import measure

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('output', type=Path)
parser.add_argument('--rounds', type=int, default=3)
parser.add_argument('--seconds', type=int, default=5)
parser.add_argument('--sweep', action='store_true')
args = parser.parse_args()
if not __debug__:
    parser.error("validation requires Python assertions")
cases = [('larust', 'posts', 5), ('laravel5', 'posts', 5),
         ('larust', 'typed', 5), ('larust', 'generic', 5)]
if args.sweep:
    cases = [('larust', endpoint, readers) for endpoint in ['posts', 'page']
             for readers in [1, 2, 5, 10]]
with args.output.open('x', encoding='utf-8') as out:
    for i in range(args.rounds):
        for app, endpoint, readers in (cases if i % 2 == 0 else reversed(cases)):
            os.environ.update(BENCH_READERS=str(readers), PROBE_READERS=str(readers))
            row = measure(app, f'{endpoint}-{readers}', 50, args.seconds, endpoint=endpoint)
            row.update(round=i+1, readers=readers)
            print(json.dumps(row), file=out, flush=True)
            print(i+1, app, endpoint, readers, round(row['http_200_per_second']), flush=True)
