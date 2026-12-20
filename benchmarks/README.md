# Larust benchmarks

The SQLite comparison runs Larust and Laravel Rust 0.2.0 on the same
101-post dataset and verifies the response payload and HTTP status
codes. The benchmark records successful requests per second, p99
latency, and peak resident memory.

## Default ORM on Windows

December 19, 2026. The full suite used three five-second samples per
framework and workload. All 54 recorded samples returned HTTP 200
responses with zero transport errors. Two earlier partial runs are
excluded. The verified rerun was conducted after the reported debug
builds and test server had stopped.

| Workload | Larust req/s | Laravel Rust req/s | Larust p99 ms | Laravel Rust p99 ms | Larust peak MiB | Laravel Rust peak MiB |
|---|---:|---:|---:|---:|---:|---:|
| ORM list, 101 posts | 50,149 | 6,571 | 1.44 | 9.33 | 20.51 | 21.41 |
| Indexed lookup with `limit(1).get()` | 90,578 | 47,352 | 1.42 | 1.25 | 14.39 | 21.09 |
| Count all posts (worker rerun) | 106,716 | 54,173 | 1.07 | 1.10 | 14.25 | 21.18 |
| Return first 25 posts for one user | 36,839 | 13,888 | 1.72 | 4.22 | 15.53 | 20.75 |
| Eager-load authors for 101 posts | 35,454 | 4,787 | 2.02 | 13.65 | 23.39 | 27.41 |
| Read pages during inserts | 37,467 | 7,647 | 1.54 | 10.67 | 15.48 | 19.24 |
| Insert during page reads | 333 | 227 | 26.13 | 274.06 | 15.48 | 19.24 |

Larust's ORM list handled about **7.6×** the throughput. The original
suite recorded 11.5 million successful responses. The count row uses
the later rerun described below.
The Windows fixture executables measured 8.56 MiB for Larust and
27.27 MiB for Laravel Rust.

[Raw Windows rerun data](posts-list-comparison/matched/head-to-head-windows-verified.jsonl)

## Default ORM on Ubuntu under WSL2

The same three-round suite ran after the Windows measurements. All 54
samples finished with HTTP 200 responses and zero transport errors.
The count row uses the later rerun described below.

| Workload | Larust req/s | Laravel Rust req/s | Larust p99 ms | Laravel Rust p99 ms | Larust peak MiB | Laravel Rust peak MiB |
|---|---:|---:|---:|---:|---:|---:|
| ORM list, 101 posts | 34,161 | 4,830 | 2.35 | 13.70 | 18.90 | 25.39 |
| Indexed lookup with `limit(1).get()` | 137,101 | 41,632 | 0.97 | 1.42 | 17.22 | 26.31 |
| Count all posts (worker rerun) | 143,318 | 44,710 | 1.27 | 1.33 | 16.55 | 26.09 |
| Return first 25 posts for one user | 35,973 | 12,207 | 1.76 | 4.66 | 16.06 | 26.12 |
| Eager-load authors for 101 posts | 25,528 | 3,314 | 2.73 | 18.32 | 19.77 | 37.16 |
| Read pages during inserts | 33,396 | 11,805 | 1.71 | 4.52 | 16.74 | 26.66 |
| Insert during page reads | 2,358 | 1,345 | 2.58 | 4.93 | 16.74 | 26.66 |

Larust’s ORM list handled about **7.1×** the throughput. The full suite
recorded 15.4 million successful responses. The stripped Linux fixture
executables measured 8.51 MiB for Larust and 25.08 MiB for Laravel Rust.

[Raw WSL2 data](posts-list-comparison/matched/head-to-head-wsl-verified.jsonl)

## SQLite count rerun

The default ORM now sends eligible file-backed SQLite counts to its
dedicated read workers. Each request executes `SELECT COUNT(*)` and
returns the JSON number 101. The runner verifies that the count
changes after a committed delete, then records five six-second samples
per path at 50 concurrent clients and five read connections. Larust's
explicit `count_on()` route gives a same-build SQLx control.

| Environment | Larust default req/s | Laravel Rust default req/s | Larust SQLx control req/s |
|---|---:|---:|---:|
| Windows | 106,716 | 54,173 | 44,812 |
| Ubuntu under WSL2 | 143,318 | 44,710 | 26,276 |

Larust's default count handled **1.97×** Laravel Rust's throughput on
Windows and **3.21×** under WSL2. It handled **2.38×** and **5.45×**
the throughput of its own SQLx control, respectively. All 30 recorded
samples returned HTTP 200 with zero transport errors or retries.
The original count results are in the full-suite logs above.
[Raw Windows count data](posts-list-comparison/matched/count-workers-windows.jsonl)
and [raw WSL2 count data](posts-list-comparison/matched/count-workers-wsl.jsonl)
include each sample's latency and memory.

After building both fixtures, reproduce the count-only comparison with
the following commands.

```sh
python -B head_to_head.py counts-local.jsonl --cases count --count-control --rounds 5 --seconds 6
python -B summarize.py counts-local.jsonl
```

## Diagnostic controls

With the same SQLite worker and serializer, Larust and Laravel Rust
served 75,081 and 73,372 req/s on Windows, and 96,945 and 94,773 req/s
under WSL2. The medians were within **2.3%** in both environments, with
overlapping sample ranges.

The HTTP-only ping reached 101,962 and 94,007 req/s on Windows, and
226,806 and 189,011 req/s under WSL2. Both raw data files include p99
latency and peak memory for these controls.

## Point reads and indexed pagination

Both fixtures call their framework's `Post::find(1)` on the 101-post dataset
and return a one-element JSON list. The existence endpoint checks the same
primary key and returns a JSON boolean. The runner verifies that the lookup
sees a committed update and that both endpoints see a committed delete.
Larust's same-build SQLx controls fetch and decode the model using
`first_on()`.

The indexed page fixture distributes 100,000 posts evenly across 1,000
user IDs and creates the same `(user_id, id)` index for both frameworks.
The runner checks that SQLite can use the index for the page query, then
validates the 25 matching posts in ascending ID order. This workload
measures a first page filtered by user.

Five five-second samples per path used 50 concurrent clients and five
read connections. All 80 samples returned HTTP 200 without transport
errors or retries. The table reports medians for the default ORM calls.

| Environment | Workload | Larust req/s | Laravel Rust req/s | Larust p99 ms | Laravel Rust p99 ms | Larust peak MiB | Laravel Rust peak MiB |
|---|---|---:|---:|---:|---:|---:|---:|
| Windows | `Model::find()` | 102,958 | 53,552 | 1.14 | 1.10 | 14.37 | 21.00 |
| Windows | `exists()` | 105,046 | 55,137 | 1.10 | 1.06 | 14.25 | 21.07 |
| Windows | Indexed page, 100,000 posts | 41,022 | 13,780 | 1.51 | 4.16 | 15.76 | 21.16 |
| Ubuntu under WSL2 | `Model::find()` | 145,327 | 43,350 | 0.94 | 1.37 | 17.26 | 25.36 |
| Ubuntu under WSL2 | `exists()` | 143,932 | 44,590 | 1.23 | 1.31 | 16.58 | 25.68 |
| Ubuntu under WSL2 | Indexed page, 100,000 posts | 34,554 | 12,123 | 1.77 | 4.72 | 16.13 | 26.14 |

The default Larust `find()` handled **2.29×** its SQLx model control's
throughput on Windows (44,885 req/s) and **5.52×** under WSL2
(26,314 req/s). The default `exists()` handled **2.33×** and **5.47×**
its controls, respectively. [Raw Windows data](posts-list-comparison/matched/point-reads-windows.jsonl),
[raw WSL2 data](posts-list-comparison/matched/point-reads-wsl.jsonl).

```sh
python -B head_to_head.py point-reads-local.jsonl --cases first exists page-indexed --point-control --rounds 5 --seconds 5
python -B summarize.py point-reads-local.jsonl
```

## What the workloads measure

- **Framework ORM.** List 101 posts, look up one post by primary key,
  count all posts, load a 25-post page, and eager-load the authors of
  101 posts. Both applications use their own query builders and model
  decoders.
- **Shared JSON.** Both applications call exactly the same
  [SQLite worker and serializer](posts-list-comparison/matched/shared_json.rs).
  Each request executes a fresh query and returns the 10,177-byte JSON
  response. Laravel Rust's fixture imports Larust's worker pool for this
  route alone. The results show how each application serves the same
  database and serialization code.
- **Mixed load.** A 25-post page is read by 45 clients while five other
  clients insert posts into the same database. The runner checks the
  committed rows. Larust has five readers plus its dedicated writer.
  Laravel Rust shares its five pooled connections between the workloads.
  This workload measures the impact of the two connection strategies.
- **HTTP control.** A small JSON response measures HTTP throughput
  without SQLite.

## Reproduce

Run these commands from `benchmarks/posts-list-comparison/matched`.
The fixtures use Rust 1.99.0, Tokio 1.54.2, SQLx 0.9.1, and bundled
SQLite 3.54.1. Both release profiles use thin LTO and strip symbols.
Install oha 1.17.0 and Python 3, then build both applications before
starting the timed runs. The output filename must be new.

```sh
cargo +1.99.0 build --release --locked --manifest-path larust/Cargo.toml --features head-to-head
cargo +1.99.0 build --release --locked --manifest-path laravel/Cargo.toml --features head-to-head
python -B head_to_head.py head-to-head-local.jsonl --rounds 3 --seconds 5
python -B summarize.py head-to-head-local.jsonl
```

The runner starts one app at a time on loopback and creates a fresh
temporary SQLite WAL database for every sample. The client and server
share the machine. It alternates which framework runs first and uses
50 concurrent connections per sample, including the 45/5 client split
for mixed load. Windows and Ubuntu under WSL2 use the same Core i9-10900K
host with 20 logical CPUs. Compare frameworks within each environment.
Tail latency is the median of the per-run p99 values.
Peak memory is the median of the lifetime peaks for the server process.
Throughput divides HTTP 200 responses by elapsed time, including the
time to finish requests still in flight. The runner retries a read sample
if the load generator records a transport error and logs the retry
count. A payload or HTTP status mismatch fails validation.
Use `--cases posts shared-json` for a shorter run, or `--verify-only`
to check the shared route against updates, escaping, and an empty table.
Set `BENCH_OHA` if oha has another executable name. If you build both
fixtures into a shared Cargo target directory, set `BENCH_TARGET_DIR`
to that directory before running the suite.

## Earlier measurements

- [Laravel Rust comparison, including PostgreSQL and MariaDB](posts-list-comparison/matched/README.md)
- [SQLite read path experiments, including native decoding and JSON projection](posts-list-comparison/matched/THROUGHPUT.md)
- [Historical results and the withdrawn read claim](posts-list-comparison/README.md)
