# SQLite read throughput

These runs use the same Larust HTTP server and the same file-backed WAL
fixture with 101 posts and a 10,177-byte JSON response. SQLite memory
accounting stayed enabled. The runner counts successful HTTP 200 responses,
checks the returned records and total bytes, and verifies that each live
endpoint observes an external update and deletion. The server and oha
client share the Windows benchmark machine.

## Isolating the cost

Three alternating four-second runs per endpoint, with 50 HTTP clients and
five database readers. The first series used the prototype before
dedicated workers became the default for eligible model lists.

| Path | Median req/s | Median p99 ms |
|---|---:|---:|
| Existing ORM | 6,389 | 10.96 |
| Typed SQLx rows | 6,365 | 9.83 |
| SQLite produces JSON through SQLx | 16,302 | 3.62 |
| Dedicated SQLite workers return owned models | 61,765 | 1.12 |
| Dedicated SQLite workers produce JSON in SQL | 17,534 | 3.49 |
| Dedicated SQLite workers serialize borrowed rows | 67,482 | 1.03 |
| In-memory models serialized on each request | 87,822 | 1.12 |
| Prebuilt JSON body | 100,676 | 0.98 |
| Tiny ping response | 100,972 | 1.00 |

The dedicated workers call SQLite and decode or serialize the complete
result in one operation. SQLx's SQLite path duplicates SQLite values and
sends owned rows from a background worker before Larust can decode them. The
typed control removes generic row conversion with similar throughput,
while returning a single SQL-generated JSON value through SQLx raises
throughput. These comparisons identify the cost of processing and
transferring rows as a group of bottlenecks. They do not isolate the cost
of each allocation or thread handoff.

The in-memory controls skip SQLite after warming up. Serving 100,000
of these full responses per second moves about 1.02 GB/s of payload before
HTTP and TCP overhead. At this rate the network transfer alone is about
8.1 Gbit/s. These runs used local loopback.

The [initial raw runs](throughput-5.jsonl) retain every response count
and latency distribution.

## Dedicated worker pool

The Larust worker pool repeated the comparison with the same payload and
three alternating four-second runs at 50 clients. Every measured response
was HTTP 200.

| Path | Workers | Median req/s | Median p99 ms |
|---|---:|---:|---:|
| Existing ORM | 5 readers | 6,832 | 8.88 |
| Worker returns owned models | 5 | 72,024 | 1.04 |
| Worker serializes borrowed rows | 5 | 80,404 | 0.94 |
| Worker returns owned models | 10 | 74,651 | 1.50 |
| Worker serializes borrowed rows | 10 | 83,710 | 1.48 |
| Prebuilt JSON body | 5-reader trial | 103,696 | 0.94 |

Doubling the worker count increased borrowed-row throughput by about 4%
and raised p99 latency. Five workers gave the lowest p99 of the live
paths in these runs. See the [five-reader runs](throughput-workers-5.jsonl)
and [ten-reader runs](throughput-workers-10.jsonl).

The final build, which also closes any read transaction a callback leaves
open, confirmed 85,040 fresh responses/s with ten workers and borrowed
serialization (1.42 ms median p99). It returned 74,197/s from workers
returning owned models and 103,507/s from the prebuilt body. The ordinary
ORM ran at 4,869/s in that series with ten readers. See the [three
five-second confirmation runs](throughput-final.jsonl).

## Default ORM with dedicated workers

Four alternating five-second runs with 50 clients and five readers used
the same 101-post dataset, payload, and release binary. Each response
was HTTP 200. The default ORM still runs the model's `FromRow<AnyRow>`
decoder. The custom serializer reads and encodes SQLite values within
the worker.

| Path | Median req/s | Median p99 ms |
|---|---:|---:|
| Default ORM `get()` | 48,068 | 1.50 |
| Typed SQLx `get_sqlite_fast()` | 6,237 | 9.83 |
| Explicit SQLx `get_on()` | 4,210 | 13.45 |
| Worker serializes borrowed rows | 71,679 | 1.15 |

The default ORM delivered 7.7× the throughput of the typed SQLx control.
The custom response's earlier 85,040/s used ten workers in a separate
trial. See the [default ORM raw results](default-workers.jsonl).

## Native decoders and query-builder JSON

The Windows benchmark used three five-second samples per endpoint with
five readers and 50 HTTP clients. The mixed workload used 45 page clients
and five insert clients. Values below are medians. Peak memory is the
server process's lifetime peak resident memory. The primary-key lookup
routes return the same one-element JSON list.

| Windows workload | Successful req/s | p99 ms | Peak MiB |
|---|---:|---:|---:|
| List 101 posts, default ORM | 48,134 | 1.50 | 20.72 |
| List 101 posts, native model decoder | 55,769 | 1.27 | 18.74 |
| List 101 posts, query-builder JSON projection | 72,012 | 0.99 | 17.77 |
| Primary-key lookup, default worker with `limit(1).get()` | 93,698 | 1.29 | 14.20 |
| Primary-key lookup, `first_sqlite_decoded()` | 96,667 | 1.23 | 14.25 |
| Primary-key lookup, explicit SQLx `get_on()` | 41,778 | 1.42 | 14.38 |
| Primary-key lookup, existing `first()` | 40,714 | 1.48 | 14.35 |
| Existing `count()` | 42,228 | 1.41 | 14.55 |
| Read a 25-post page | 36,714 | 1.80 | 15.13 |
| Read pages during inserts | 35,603 | 1.65 | 15.61 |
| Insert during page reads | 337 | 22.56 | 15.61 |

The model decoder raised list throughput by 16%. Direct projection raised
it by about 50%. Throughput ranges overlapped for the two worker-backed
primary-key lookups. The runner verified JSON payloads, fresh commits,
escaping, empty results, and inserted row counts. A Windows socket
exhaustion error rejected one timed sample. The remaining routes for
that round were rerun as a group. See the [Windows runs](enhancements-windows.jsonl)
and [replacement samples](enhancements-windows-supplement.jsonl).

### Ubuntu under WSL2

The same workloads ran in Ubuntu under WSL2 on the same host. SQLite
used the runner's Linux temporary directory. Compare changes within each
environment, since the OS, allocator, filesystem, and loopback differ.

| WSL2 workload | Successful req/s | p99 ms | Peak MiB |
|---|---:|---:|---:|
| List 101 posts, default ORM | 34,213 | 2.13 | 19.12 |
| List 101 posts, native model decoder | 54,043 | 1.28 | 18.41 |
| List 101 posts, query-builder JSON projection | 105,525 | 0.88 | 18.86 |
| Primary-key lookup, default worker with `limit(1).get()` | 138,018 | 0.97 | 17.20 |
| Primary-key lookup, `first_sqlite_decoded()` | 141,778 | 1.09 | 16.79 |
| Primary-key lookup, explicit SQLx `get_on()` | 25,751 | 2.22 | 14.57 |
| Primary-key lookup, existing `first()` | 25,672 | 2.21 | 14.40 |
| Existing `count()` | 26,091 | 2.20 | 14.65 |
| Read a 25-post page | 35,348 | 1.78 | 15.96 |
| Read pages during inserts | 33,474 | 1.69 | 17.49 |
| Insert during page reads | 2,442 | 2.49 | 17.49 |

The JSON projection ranged from 98,952 to 105,848 successful req/s.
Every request executed a fresh SQLite query and returned the 10,177-byte
JSON response. See the [WSL2 runs](enhancements-wsl.jsonl).

## Reproduce

Use the same toolchain and load generator as the matched comparison.
From this directory, build the fixture with its diagnostic routes.
The `posts` endpoint uses the current default ORM path. The
`sqlx-orm` endpoint uses an explicit SQLx pool. Each output path must be new.

```sh
cargo +1.99.0 build --release --locked --manifest-path larust/Cargo.toml --features read-throughput
python -B throughput.py local.jsonl
python -B summarize.py local.jsonl
```

Build the fixture on the platform you want to test before collecting
the expanded results. Peak memory uses the Windows peak working set or
Linux `VmHWM`. When using a separate Cargo target directory, set
`BENCH_TARGET_DIR` to that directory. Set `BENCH_OHA` if the oha
executable is installed under a different name.

```sh
python -B throughput.py expanded.jsonl --rounds 3 --seconds 5 --memory --endpoints posts decoded query-json lookup lookup-decoded lookup-sqlx first count page mixed
python -B summarize.py expanded.jsonl
```
