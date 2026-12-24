# Matched API benchmarks against Laravel Rust

See the [current default ORM results](../../README.md) for the latest
SQLite comparison and reproduction commands.

The archived SQLite tests below compare Larust after its SQLx 0.9.1
upgrade with Laravel Rust 0.2.0. Both used Rust 1.99.0, the system allocator,
thin LTO, and stripped symbols on one Windows x64 machine with a Core i9-10900K. Server,
client, and database ran locally. Memstatus was enabled in both SQLite builds.

## Archived SQLite benchmarks

The [standalone benchmark README](../../README.md) reports the current
head-to-head Windows and WSL2 measurements. The
[SQLite throughput experiments](THROUGHPUT.md) report the newer
default ORM, custom fresh reads, and HTTP-only controls for the same
101-post response. The framework comparison below predates default
read workers.

Four alternating 10-second runs per app and workload. Rates count HTTP 200
responses per elapsed second, including time to drain requests. The p99
columns report the median of the individual runs' p99 values.

| Workload | Larust req/s | Laravel Rust req/s | Larust p99 ms | Laravel Rust p99 ms |
|---|---:|---:|---:|---:|
| List 101 posts | 6,692 | 6,475 | 9.00 | 9.24 |
| First 25 posts by user ID and ascending post ID | 14,158 | 13,805 | 4.18 | 4.32 |
| Read pages during inserts | 13,947 | 7,051 | 3.81 | 14.94 |
| Insert during page reads | 347 | 207 | 24.69 | 271.78 |

The list and page endpoints used 50 concurrent clients. The mixed workload
used separate closed-loop streams with 45 page clients and five insert
clients. Larust used five list readers plus a dedicated writer. Laravel
Rust used a shared pool with a five-connection limit. The clients sent new
requests as they completed, so the client split describes concurrency.
All samples returned HTTP 200 with zero transport errors. The runner
compared seeded rows and response sizes, and reconciled the successful
inserts with the rows written to disk. Each sample used a fresh file-backed
SQLite database in WAL mode. The page query applies a filter, sort, and
limit. It has no total-count query.

The stripped SQLite executables from this series measured 8,256,512 bytes
(7.87 MiB) for Larust and 27,922,944 bytes (26.63 MiB) for Laravel Rust.
These sizes cover the corresponding benchmark fixtures. The [raw SQLite
runs](verified-4x10.jsonl) include every run and status count.

### Eager loading

Loading 101 posts with their authors yielded 5,302 successful responses/s
for Larust (11.37 ms median p99) and 4,802/s for Laravel Rust (14.71 ms).
The dataset distributes the posts across 20 authors. Larust uses
`Post::load_user` and Laravel Rust uses `with(Post::user)`. Each returns
the same 14,180 bytes of JSON and loads the relationship in a batch.
All four alternating 10-second runs per app used 50 clients and completed
with only HTTP 200 responses. See the [relationship runs](related.jsonl).

### List size and peak memory

This archived sweep predates Larust's default SQLite read workers. See
the [current Windows list-size sweep](../../README.md#sqlite-list-size-on-windows).

Three alternating three-second runs per size at 50 clients. The 25-row
fixture lists a table containing 25 rows. The page test above reads the
first 25 rows of a larger table. Peak working set measures the whole
server process on Windows. The table reports the median of each run's peak.

| Rows | Larust req/s | Laravel Rust req/s | Larust p99 ms | Laravel Rust p99 ms | Larust peak MiB | Laravel Rust peak MiB |
|---:|---:|---:|---:|---:|---:|---:|
| 1 | 41,174 | 50,251 | 1.41 | 1.21 | 15.51 | 20.71 |
| 25 | 18,704 | 21,202 | 3.27 | 2.92 | 14.99 | 19.84 |
| 101 | 6,447 | 6,296 | 9.20 | 9.45 | 16.51 | 21.22 |
| 1,000 | 632 | 623 | 91.19 | 99.54 | 16.43 | 23.02 |

Laravel Rust led on the 1- and 25-row fixtures. Throughput ranges overlap
at 1,000 rows. The Larust server had a lower median peak working set
at every tested size. See the [size sweep](sizes.jsonl).

### What moved SQLite reads

The earlier equal-reader test produced 2,810 successful lists/s for Larust
and 6,456 for Laravel Rust. In a follow-up after upgrading SQLx and
switching Larust model lists to native SQLite rows, Larust's new default
handled 6,671 lists/s, compared with 4,355 through its generic SQLx
`Any` path in the same series. That is about a 53% improvement on the
upgraded dependency set. Explicit typed model decoding handled 6,635/s.
In a one-, two-, five-, and ten-reader sweep, five readers had the highest
median for the 101-row list and the 25-row page on this machine. The [path
comparison](upgraded.jsonl), [reader sweep](sweep.jsonl), and [historical
diagnostics](READS.md) retain the raw runs and engine tests.

## PostgreSQL and MariaDB

Five five-second runs per app on native Windows at 50 clients and a pool
limit of ten connections. Both apps used their default ORM to serve the
same 101 posts and 10,177 bytes of JSON. All measured responses were HTTP 200.

| Database | Larust req/s | Laravel Rust req/s | Larust p99 ms | Laravel Rust p99 ms |
|---|---:|---:|---:|---:|
| PostgreSQL 17.12 | 30,569 | 26,822 | 1.94 | 2.31 |
| MariaDB 10.4.32 | 26,983 | 23,830 | 2.32 | 2.70 |

The MariaDB run exercised the MySQL driver with `BIGINT` and `VARCHAR`
columns. Both ORMs use database-specific SQLx connections for these lists.
The results include HTTP handling, database access, model decoding, and
JSON serialization. See the
[PostgreSQL runs](postgres-reads-pool-tuning.jsonl),
[MariaDB runs](mariadb-reads-pool-tuning.jsonl),
and [default single-row insert comparison](../../README.md#mariadb-and-postgresql).
The [MariaDB group-commit comparison](../../README.md#mariadb-single-row-group-commit)
reports opt-in results at 1, 5, 10, and 50 concurrent clients.

### Native model decoding

Larust's opt-in `#[native_server_reads]` decoder builds models directly from
SQLx server rows. Each application returned the same JSON with 50 clients
on native Windows. The runner used five four-second samples for 101 posts
and three for 1,000 posts. All 48 samples had zero HTTP or transport errors.

| Server | Posts | Larust native req/s | Larust default req/s | Laravel Rust req/s | Larust native p99 ms | Larust default p99 ms | Laravel Rust p99 ms |
|---|---:|---:|---:|---:|---:|---:|---:|
| PostgreSQL 17.12 | 101 | 30,773 | 29,715 | 26,684 | 1.95 | 1.97 | 2.37 |
| PostgreSQL 17.12 | 1,000 | 7,631 | 7,512 | 5,568 | 7.76 | 8.00 | 11.10 |
| MariaDB 10.4.32 | 101 | 26,635 | 26,354 | 23,542 | 2.30 | 2.30 | 2.74 |
| MariaDB 10.4.32 | 1,000 | 6,601 | 6,053 | 4,859 | 9.83 | 10.52 | 13.78 |

[Raw native model decoding samples](native-server-reads.jsonl)

## Reproduce the current comparisons

Run from this directory with Rust 1.99.0, Python 3.12, and oha 1.17.0. Use
fresh output filenames. Let both builds finish before measuring.

```sh
cargo +1.99.0 build --release --locked --manifest-path larust/Cargo.toml
cargo +1.99.0 build --release --locked --manifest-path laravel/Cargo.toml
python -B verify.py local.jsonl
python -B summarize.py local.jsonl
```

The runner also supports eager loading posts with their authors and tests
list size at 1, 25, 101, and 1,000 rows. The size runs record the server's
peak working set on Windows.

```sh
python -B verify.py local-related.jsonl --related
python -B verify.py local-sizes.jsonl --sizes --rounds 3 --seconds 3
```

For the path comparison and reader sweep, rebuild Larust with the probe
routes enabled.

```sh
cargo +1.99.0 build --release --locked --manifest-path larust/Cargo.toml --features read-probe
python -B compare.py local-compare.jsonl
python -B compare.py local-sweep.jsonl --sweep --seconds 3
```

The Windows server database runner initializes disposable loopback servers.
For PostgreSQL it requires `psycopg` and PostgreSQL's `initdb.exe`,
`postgres.exe`, and `pg_ctl.exe`. For MariaDB it uses the Windows tools
`mysql_install_db.exe`, `mysqld.exe`, `mysql.exe`, and `mysqladmin.exe`.
Pass the directory containing the relevant tools. Rebuild both fixtures
without `servers` when returning to the SQLite tests.

```sh
cargo +1.99.0 build --release --locked --manifest-path larust/Cargo.toml --features head-to-head,servers
cargo +1.99.0 build --release --locked --manifest-path laravel/Cargo.toml --features head-to-head,servers
python -B servers.py postgres "C:/path/to/postgres/bin" local-pg.jsonl --rounds 5
python -B servers.py mysql "C:/xampp/mysql/bin" local-maria.jsonl --rounds 5
```

For the decoder comparison, build both fixtures into the same target
directory. Save the default Larust executable before enabling the native
decoder in the Larust fixture. Use `mysql` with the MariaDB tools directory
for the MariaDB samples. These commands use a shell such as Git Bash.

```sh
export CARGO_TARGET_DIR="$PWD/target/native-server-reads"
export BENCH_TARGET_DIR="$CARGO_TARGET_DIR"
cargo +1.99.0 build --release --locked --manifest-path larust/Cargo.toml --features head-to-head,servers
cargo +1.99.0 build --release --locked --manifest-path laravel/Cargo.toml --features head-to-head,servers
cp "$CARGO_TARGET_DIR/release/bench-larust.exe" "$CARGO_TARGET_DIR/release/bench-larust-baseline.exe"
cargo +1.99.0 build --release --locked --manifest-path larust/Cargo.toml --features head-to-head,native-server-reads
python -B servers.py postgres "C:/path/to/postgres/bin" local-pg-native-101.jsonl --larust-baseline --rows 101 --rounds 5 --seconds 4
python -B servers.py postgres "C:/path/to/postgres/bin" local-pg-native-1000.jsonl --larust-baseline --rows 1000 --rounds 3 --seconds 4
```

## Pre-upgrade results on 2026-12-18

Four runs per row. Throughput counts HTTP 200 responses per second.
The errors column totals all four runs. There were no transport errors.
Every measured successful POST corresponded to a new row, including
in runs with some failed requests.

| Workload | Clients | App | Median/s | Min to max/s | p50 ms | p99 ms | HTTP errors |
|---|---:|---|---:|---:|---:|---:|---:|
| List 101 | 50 | Larust | 2,813 | 2,654 to 2,836 | 17.73 | 19.47 | 0 |
| List 101 | 50 | Laravel Rust | 4,636 | 4,333 to 4,755 | 10.71 | 13.41 | 0 |
| Create | 50 | Larust | 334.5 | 323 to 341 | 146.56 | 183.67 | 0 |
| Create | 50 | Laravel Rust | 310.2 | 290 to 321 | 126.36 | 351.99 | 46 |
| Create | 50 | Laravel Rust, one connection | 333.1 | 314 to 338 | 148.59 | 169.41 | 0 |
| List 101 | 1 | Larust | 2,805 | 2,710 to 2,829 | 0.35 | 0.45 | 0 |
| List 101 | 1 | Laravel Rust | 3,422 | 3,376 to 3,506 | 0.28 | 0.40 | 0 |
| Create | 1 | Larust | 330.3 | 320 to 336 | 2.91 | 4.24 | 0 |
| Create | 1 | Laravel Rust | 324.9 | 286 to 331 | 2.94 | 4.99 | 0 |
| Ping | 50 | Larust | 101,933 | 95,601 to 105,750 | 0.47 | 0.99 | 0 |
| Ping | 50 | Laravel Rust | 95,330 | 90,861 to 98,125 | 0.50 | 1.02 | 0 |

Laravel Rust delivered about 65% more successful lists per second at
50 clients. Larust led by about 8% on successful creates with the default
pools and completed 20,211 with no errors. Laravel Rust completed 19,133
with 46 HTTP 500s (0.24%). Its median response was quicker, but its
slowest responses took over five seconds in every round. Limiting its
pool to one connection brought it within 0.5% of Larust's median rate
and all 19,979 writes succeeded. This suggests pool contention matters,
though the HTTP status alone cannot establish the cause of each failure.
Write p99 varied substantially. Larust reached 381 ms in round three
and the one-connection Laravel Rust variant reached 510 ms in round four.

The release executables were 7.70 MiB for Larust and 26.63 MiB for
Laravel Rust. These figures apply to the two small test programs as built.

[Raw runs](results.jsonl) include the HTTP status distributions, latency
histograms, actual durations, executable sizes and row counts.

### Equal read pool comparison

[Four more alternating pairs](pool.jsonl) at 50 clients and five read
connections per app gave 2,810 successful lists/s for Larust (2,660 to
2,827, median p99 19.29 ms) and 6,456 for Laravel Rust (6,100 to 6,461,
median p99 9.69 ms). All 366,580 responses were HTTP 200. Laravel Rust
led by 2.30x here. Its larger default connection limit does not explain
the original lead. This run used a rebuilt Laravel binary (27,913,216
bytes) with the original one-connection switch generalized to accept
a numeric limit. The included runner and fixture use that generalized
switch for both comparisons. Other code and build options were unchanged.

### Why the old read result is unreliable

The [demo API](../../../demo/routes/api.rs) applies a 60/minute throttle.
A [15-second replay](throttle.json) with 50 clients against the existing
December 4 demo executable reported 97,558 requests/s and 100% success
in the oha summary. The status breakdown was 60 HTTP 200s and 1,464,349
HTTP 429s. The original runs' status counts aren't available to verify.
The old throughput ratio should be withdrawn. The original schemas
also differed by two timestamp fields.

To check an existing demo release locally, run
`python run.py --demo demo-check.json`. The probe uses a disposable
root and database. The executable tested had SHA-256
`74f7080cc57e2a355af792ff49c386b97ff6ef51d1824d47a66d2656c5366dd3`.

This is a local HTTP comparison of two small apps, using Larust 0.22.0 from
commit `81462daf4a8d` and `laravel-rust` 0.2.0 with its SQLite feature.
Both run on Tokio 1.54.2 with Rust 1.99.0, the system allocator, thin LTO,
symbols stripped and incremental compilation off. Each app uses the ORM and
HTTP server provided by its framework. The original builds used different SQLx versions
(0.8.6 and 0.9.1 respectively) and SQLite bindings.

## Original workload commands

Running these commands now uses the upgraded checkout. The earlier numbers
above used the original 0.8.6 dependency graph.

Run from this directory with Rust 1.99.0, Python 3.12 and oha 1.17.0.
Use fresh output filenames. Allow both builds to finish before measuring.

```sh
cargo +1.99.0 build --release --locked --manifest-path larust/Cargo.toml
cargo +1.99.0 build --release --locked --manifest-path laravel/Cargo.toml
python run.py --smoke check.jsonl
python run.py local.jsonl
python summarize.py local.jsonl
python run.py --read-pool pool.jsonl
python summarize.py pool.jsonl
```

The runner expects Cargo's default target directory for each manifest.
It starts one app at a time on a random loopback port. Every sample gets a
new temporary directory and a file-backed SQLite database in WAL mode
seeded with 101 rows. On the test machine the system temp directory was
on C:. Storage latency matters for writes. No project database is used.

- `GET /api/posts` runs `Post::query().get()` and serializes the same
  four fields (id, user_id, title, content). The runner checks every field
  before and after load and verifies aggregate body bytes against the
  10,177-byte sample. No demo throttle, sessions, or response cache.
- `POST /api/posts` accepts the same JSON via each framework's Axum JSON
  extractor, creates one row with the ORM and returns the created model.
  The runner checks the sample response, counts matching rows and records
  inserts separately from HTTP successes. The one probe and 50 warm-up
  writes are excluded from measured inserts.
- `GET /api/ping` returns `{"ok":true}` without touching SQLite, to
  give a sense of HTTP and client overhead.

Each of four rounds reverses the previous order within each workload.
After 500 warm-up GETs or 50 POSTs, oha sends as many requests as possible
with compression and redirects disabled, a 12-second timeout and `-w`
to let pending requests finish. At 50 clients list and create run for
15 seconds each and ping for 4 seconds. Single-client checks run for
5 seconds. `laravel1` caps Laravel Rust's pool at one connection for
writes. The separate `--read-pool` series uses 10-second runs at 50
clients with five read connections per side (`laravel5`). Larust normally
uses up to five connections for this read path and a dedicated writer.
Laravel Rust's default pool allows ten.

Throughput is HTTP 200 count divided by elapsed seconds including drain time.
Percentiles describe responses including any HTTP failures. Summary values
are medians across runs, with min and max for throughput. The client and
server shared one Windows x64 machine (Core i9-10900K, 20 logical CPUs),
with no process isolation. Absolute rates depend on storage, CPU load and
client limits. These results cover only these endpoints and configurations.
