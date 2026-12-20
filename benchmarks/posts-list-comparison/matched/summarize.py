"""Report median successful responses/sec and median per-run percentiles."""
from collections import Counter, defaultdict
import json
from pathlib import Path
from statistics import median
import sys

groups = defaultdict(list)
for line in Path(sys.argv[1]).read_text().splitlines():
    row = json.loads(line)
    groups[row["case"], row["clients"], row["framework"]].append(row)

print("workload clients framework runs median_rps min max median_p50_ms median_p99_ms HTTP errors peak_working_set_mib")
for key, runs in groups.items():
    rates = [r["http_200_per_second"] for r in runs]
    codes, errors = Counter(), Counter()
    for r in runs:
        codes.update(r["oha"]["statusCodeDistribution"])
        errors.update(r["oha"]["errorDistribution"])
    latencies = [r["oha"]["metrics"]["latency_ms"] for r in runs]
    peaks = [r["peak_working_set_bytes"] for r in runs if "peak_working_set_bytes" in r]
    peak_mib = round(median(peaks) / 1024**2, 2) if peaks else "-"
    print(*key, len(runs), round(median(rates), 2), round(min(rates), 2), round(max(rates), 2),
          *(round(median(v[p] for v in latencies), 3) for p in ("p50", "p99")),
          dict(codes), dict(errors), peak_mib)
