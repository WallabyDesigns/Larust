# Larust benchmarks

This SQLite comparison uses the default ORM and connection settings in
Larust and Laravel Rust 0.2.0. Each sample starts with a fresh database
in WAL mode. Both frameworks use `INSERT ... RETURNING` for these posts.

The fixtures ran on the same Core i9-10900K host. Windows used its disk-backed
temp directory. Ubuntu under WSL2 used `/var/tmp` on the ext4 virtual disk.
Compare frameworks within each environment.

## Windows

| Workload | Larust req/s | Laravel Rust req/s | Larust p99 ms | Laravel Rust p99 ms | Larust peak MiB | Laravel Rust peak MiB |
|---|---:|---:|---:|---:|---:|---:|
| ORM list, 101 posts | 68,912 | 4,900 | 1.52 | 12.22 | 22.59 | 25.65 |
| Indexed lookup with `limit(1).get()` | 102,194 | 77,597 | 1.14 | 1.23 | 14.37 | 21.44 |
| `Model::find()` | 101,795 | 79,708 | 1.15 | 1.09 | 14.27 | 21.32 |
| Count all posts | 106,738 | 83,537 | 1.07 | 1.08 | 14.20 | 21.38 |
| `exists()` | 99,445 | 80,200 | 1.08 | 1.16 | 14.29 | 21.25 |
| First 25 posts for one user | 40,822 | 11,438 | 1.54 | 5.41 | 14.82 | 22.71 |
| Indexed 25-post page, 100,000 posts | 41,876 | 11,141 | 1.49 | 5.49 | 15.62 | 23.51 |
| Eager-load authors for 101 posts | 47,602 | 3,762 | 1.61 | 16.31 | 24.88 | 31.46 |
| Standalone single-row insert | 347 | 331 | 22.94 | 10.93 | 10.95 | 15.14 |
| Read pages during inserts | 41,935 | 13,910 | 1.38 | 3.89 | 15.80 | 23.32 |
| Insert during page reads | 348 | 188 | 21.69 | 207.60 | 15.80 | 23.32 |

All samples returned HTTP 200 with zero transport errors or retries.
[Raw Windows samples](posts-list-comparison/matched/current-default-windows.jsonl)

### SQLite list size on Windows

Both server-enabled release fixtures used their default SQLite pools and
listed the entire seeded table. The runner used 50 clients and three
three-second samples per size. It verified the returned rows and response
sizes. All 24 samples returned only HTTP 200 responses with zero transport
errors. Peak working set measures the whole server process.

| Rows | Larust req/s | Laravel Rust req/s | Larust p99 ms | Laravel Rust p99 ms | Larust peak MiB | Laravel Rust peak MiB |
|---:|---:|---:|---:|---:|---:|---:|
| 1 | 93,433 | 76,743 | 1.23 | 1.23 | 17.99 | 23.71 |
| 25 | 82,650 | 15,894 | 1.49 | 4.03 | 20.75 | 24.77 |
| 101 | 65,416 | 4,323 | 1.65 | 13.96 | 25.87 | 27.86 |
| 1,000 | 11,070 | 422 | 6.61 | 149.32 | 29.76 | 31.00 |

[Raw Windows list-size samples](posts-list-comparison/matched/current-default-sizes-windows.jsonl)

### Windows point-read latency rerun

Five four-second samples at 50 clients on the same 101-row SQLite
fixture. Both apps used their default connection settings. Every
measured response matched the expected payload and returned HTTP 200.

| Workload | Larust req/s | Laravel Rust req/s | Larust p99 ms | Laravel Rust p99 ms |
|---|---:|---:|---:|---:|
| `Model::find()` | 97,200 | 77,365 | 1.20 | 1.10 |
| Indexed lookup with `limit(1).get()` | 99,543 | 76,635 | 1.21 | 1.13 |

[Raw Windows point-read samples](posts-list-comparison/matched/sqlite-point-latency-windows.jsonl)

A `Model::find()` follow-up tried 3, 5, 8, and 10 Larust reader workers
with three four-second samples per setting. Three workers reached the
highest Larust throughput at 103,616 req/s. Eight workers had the lowest
Larust p99 at 1.125 ms. Laravel Rust's default measured 77,293 req/s and
1.094 ms p99 in the same run. [Raw reader sweep](posts-list-comparison/matched/sqlite-find-reader-sweep-windows.jsonl)

## Ubuntu under WSL2

| Workload | Larust req/s | Laravel Rust req/s | Larust p99 ms | Laravel Rust p99 ms | Larust peak MiB | Laravel Rust peak MiB |
|---|---:|---:|---:|---:|---:|---:|
| ORM list, 101 posts | 84,407 | 3,236 | 1.30 | 17.90 | 18.80 | 26.85 |
| Indexed lookup with `limit(1).get()` | 144,096 | 75,402 | 0.96 | 1.41 | 17.33 | 29.28 |
| `Model::find()` | 141,983 | 72,745 | 0.96 | 1.50 | 17.37 | 28.05 |
| Count all posts | 143,919 | 79,069 | 1.26 | 1.35 | 16.58 | 28.76 |
| `exists()` | 142,875 | 75,637 | 1.19 | 1.44 | 16.46 | 28.95 |
| First 25 posts for one user | 44,726 | 9,198 | 1.40 | 6.45 | 16.41 | 27.88 |
| Indexed 25-post page, 100,000 posts | 42,516 | 8,717 | 1.45 | 6.73 | 15.63 | 27.85 |
| Eager-load authors for 101 posts | 48,728 | 2,551 | 1.73 | 23.48 | 21.16 | 38.28 |
| Standalone single-row insert | 139 | 135 | 47.30 | 938.31 | 10.92 | 19.67 |
| Read pages during inserts | 44,236 | 12,369 | 1.29 | 4.35 | 16.30 | 28.49 |
| Insert during page reads | 142 | 109 | 50.69 | 343.30 | 16.30 | 28.49 |

Laravel Rust returned one HTTP 500 during standalone inserts. Both
fixtures recorded zero transport errors or retries.
[Raw Ubuntu under WSL2 samples](posts-list-comparison/matched/current-default-wsl.jsonl)

## Larust batch inserts

The endpoint accepts and returns 50 rows per request and commits them
in one transaction through `Model::create_many()`. The rows/s column
counts committed rows. The req/s column counts successful batch requests.

| Environment | Batch req/s | Committed rows/s | p99 ms | Peak MiB |
|---|---:|---:|---:|---:|
| Windows | 226 | 11,275 | 32.58 | 13.30 |
| Ubuntu under WSL2 | 91 | 4,533 | 69.19 | 12.21 |

## SQLite group commits

This test sends one row per HTTP request to Larust's normal create
endpoint. With `DB_SQLITE_GROUP_COMMIT=true`, concurrent requests can
share a transaction. Each request returns success after its write commits.
Both paths used disk-backed SQLite with the same durability settings.

| Environment | Clients | Autocommit req/s | Group commit req/s | Autocommit p99 ms | Group commit p99 ms |
|---|---:|---:|---:|---:|---:|
| Windows | 1 | 348 | 347 | 5.13 | 5.08 |
| Windows | 5 | 354 | 850 | 21.42 | 10.22 |
| Windows | 50 | 357 | 5,113 | 157.02 | 12.43 |
| WSL2 ext4 | 1 | 141 | 140 | 11.63 | 10.41 |
| WSL2 ext4 | 5 | 140 | 349 | 48.05 | 20.59 |
| WSL2 ext4 | 50 | 136 | 1,357 | 385.08 | 106.25 |

The WSL2 group-commit samples at 50 clients ranged from 669 to 2,008
req/s. All 36 HTTP samples returned only HTTP 200, and successful
requests matched committed rows.
[Raw Windows samples](posts-list-comparison/matched/sqlite-group-windows.jsonl),
[raw WSL2 samples](posts-list-comparison/matched/sqlite-group-wsl.jsonl).

### Adaptive SQLite single-row inserts on Windows

Everything used the same one-row HTTP workload and file-backed SQLite
WAL settings. Each result is the median of five four-second samples.
All 60 samples returned HTTP 200 with zero transport errors, and the
number of successful POSTs matched the number of committed rows.

| Clients | Larust default req/s | Laravel Rust req/s | Larust grouped req/s | Larust adaptive req/s | Larust default p99 ms | Laravel Rust p99 ms | Larust grouped p99 ms | Larust adaptive p99 ms |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | 348 | 339 | 337 | 343 | 5.06 | 5.09 | 5.32 | 5.40 |
| 5 | 349 | 323 | 834 | 836 | 23.42 | 50.60 | 9.44 | 9.50 |
| 50 | 344 | 283 | 4,910 | 4,978 | 187.16 | 192.87 | 16.23 | 15.76 |

Adaptive batching is opt-in. The five-client Laravel Rust p99 was
more variable than in the original Windows comparison. See the
[raw adaptive SQLite samples](posts-list-comparison/matched/sqlite-adaptive-inserts-windows.jsonl).

```sh
python -B group_commits.py local-inserts.jsonl --laravel --adaptive --clients 5 1 50 --rounds 5 --seconds 4
```

The direct SQL probe uses SQLite WAL with `synchronous=FULL`. It
measures committed rows per second without HTTP or an ORM.

| Transaction shape | Windows committed rows/s | WSL2 ext4 committed rows/s |
|---|---:|---:|
| One `INSERT ... RETURNING` per commit | 352 | 201 |
| 5 inserts per commit | 1,776 | 714 |
| 10 inserts per commit | 3,640 | 1,415 |
| 50 inserts per commit | 17,051 | 7,391 |

```sh
python -B group_commits.py local-group.jsonl
python -B sqlite_commits.py --rows 1000
```

## MariaDB and PostgreSQL

For single-row inserts, each application used its default ORM with five
concurrent clients and five five-second samples. Each database ran locally
on native Windows with its default durability settings. The runner reset
the fixture before every sample and verified that successful responses
matched committed rows. All timed requests returned HTTP 200.

| Server | Larust req/s | Laravel Rust req/s | Larust p99 ms | Laravel Rust p99 ms |
|---|---:|---:|---:|---:|
| MariaDB 10.4.32 (MySQL driver) | 330 | 330 | 24.56 | 24.48 |
| PostgreSQL 17.12 | 13,272 | 11,938 | 0.55 | 0.63 |

[Raw MariaDB samples](posts-list-comparison/matched/mariadb-inserts-connection-reuse.jsonl),
[raw PostgreSQL samples](posts-list-comparison/matched/postgres-inserts-connection-reuse.jsonl).
See the [101-post read comparison](posts-list-comparison/matched/README.md#postgresql-and-mariadb)
for the same databases.
The [native model decoding comparison](posts-list-comparison/matched/README.md#native-model-decoding)
also measures opt-in decoding on 101- and 1,000-post lists.

In a separate MariaDB 10.4 diagnostic, five direct PDO clients ran
prepared inserts with one autocommit per row. The median was 321 committed
rows/s for inserts alone and 325 rows/s with a same-connection lookup of
each inserted row. Both are in the same range as the HTTP comparison.
[Raw direct SQL samples](posts-list-comparison/matched/mariadb-direct-autocommit.jsonl)

### MariaDB batched commits

These native Windows runs used MariaDB 10.4.32 with five concurrent
clients and three four-second samples per batch size. The direct SQL
probe used prepared inserts and same-connection row lookups with
`innodb_flush_log_at_trx_commit=1`. The HTTP fixture used `Model::create()`
for one row and `Model::create_many()` for batches. Each batch used one
transaction. The runner verified that successful responses matched committed
rows and that every timed HTTP response was HTTP 200.

| Rows per commit | Direct SQL committed rows/s | Larust HTTP committed rows/s | Larust HTTP p99 ms |
|---:|---:|---:|---:|
| 1 | 327 | 328 | 24.86 |
| 5 | 1,604 | 1,607 | 27.18 |
| 20 | 6,493 | 6,417 | 31.91 |

HTTP latency is per request. A batch request returns all its models after
commit. [Raw direct SQL samples](posts-list-comparison/matched/mariadb-direct-grouped-commits.jsonl)
and [raw HTTP samples](posts-list-comparison/matched/mariadb-batch-http.jsonl).

### MariaDB single-row group commit

Each HTTP request inserts and returns one row through `Model::create()`.
Larust's opt-in `DB_MYSQL_GROUP_COMMIT=true` lets queued requests share a
transaction. During a burst the group writer gives a partial batch up to
1 ms to collect five creates. `DB_MYSQL_GROUP_COMMIT=adaptive` sends
creates directly until they fill the writer pool, then queues new creates
until the backlog drains.

The native Windows runs used MariaDB 10.4.32 with InnoDB and
`innodb_flush_log_at_trx_commit=1`. Each sample ran for four seconds.
The five-client case used five rounds, and the other client counts used
three. All 70 samples, including the previous Larust build, had zero HTTP
or transport errors. Successful responses matched committed rows.

| Clients | Larust default req/s | Laravel Rust req/s | Larust grouped req/s | Larust adaptive req/s | Larust default p99 ms | Laravel Rust p99 ms | Larust grouped p99 ms | Larust adaptive p99 ms |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | 122 | 122 | 124 | 123 | 14.84 | 14.50 | 13.34 | 13.35 |
| 5 | 328 | 329 | 430 | 328 | 24.53 | 24.48 | 20.35 | 24.47 |
| 10 | 653 | 651 | 509 | 648 | 24.81 | 24.79 | 25.23 | 25.09 |
| 50 | 656 | 650 | 1,566 | 1,553 | 89.84 | 136.83 | 42.42 | 41.13 |

At ten clients, Laravel Rust led the grouped mode on throughput and
p99. Adaptive throughput was close to the default paths.
[Raw matched samples](posts-list-comparison/matched/mariadb-group-commit-tuned.jsonl) ·
[Group commit configuration](../docs/database/models-and-relationships.md#postgresql-and-mysql-inserts)

#### MariaDB short-burst tuning

At five clients, the previous group writer reached 279 req/s at 24.31 ms
p99 in the same run. The short-burst wait raised throughput by 54%.
[Original group-commit samples](posts-list-comparison/matched/mariadb-single-row-group-commit.jsonl)

### MariaDB adaptive group commit

The original adaptive sweep includes the 20-client workload, which
predates the short-burst tuning. Current adaptive results appear in the
[single-row table](#mariadb-single-row-group-commit).
[Original adaptive group-commit samples](posts-list-comparison/matched/mariadb-adaptive-commit.jsonl)

Build both fixtures with `--features head-to-head,servers` to run the
server tests. PostgreSQL also uses Python's `psycopg`.

```sh
python -B servers.py mysql /path/to/mariadb/bin local-mariadb.jsonl --writes --rounds 5
python -B servers.py mysql /path/to/mariadb/bin local-mariadb-group-5.jsonl --writes --group-commit --adaptive-commit --clients 5 --rounds 5 --seconds 4
python -B servers.py mysql /path/to/mariadb/bin local-mariadb-group-50.jsonl --writes --group-commit --adaptive-commit --clients 50 --rounds 3 --seconds 4
python -B servers.py postgres /path/to/postgres/bin local-postgres.jsonl --writes --rounds 5
```

## Reproduce

Run from `benchmarks/posts-list-comparison/matched` with Rust 1.99.0,
Python 3, and oha 1.17.0. Both release profiles use thin LTO and strip
symbols. The fixtures use SQLx 0.9.1 and bundled SQLite 3.54.1.
Use a new output filename.

For the Windows list-size sweep, build both fixtures with
`--features head-to-head,servers` and run the size benchmark from the
matched fixture directory.

```sh
python -B verify.py local-sizes.jsonl --sizes --default-pools --rounds 3 --seconds 3
```

```sh
cargo +1.99.0 build --release --locked --manifest-path larust/Cargo.toml --features head-to-head
cargo +1.99.0 build --release --locked --manifest-path laravel/Cargo.toml --features head-to-head
python -B head_to_head.py local.jsonl --cases posts lookup count first exists page page-indexed related mixed create create-batch --rounds 3 --seconds 5
python -B summarize.py local.jsonl
```

On WSL2, run `export BENCH_DB_PARENT=/var/tmp` before starting the suite
to use its disk-backed location.
Set `BENCH_TARGET_DIR` if the fixtures share a Cargo target directory.

Each result is the median of three five-second samples. Read workloads
use 50 concurrent clients, standalone inserts and batches use five, and
mixed load uses 45 page clients and five insert clients. The 100,000-post
workload uses an index on `(user_id, id)` and returns the first 25 posts
for one of 1,000 users. Larust uses five SQLite readers and one writer.
Laravel Rust uses its default pool limit of ten connections.

Throughput counts HTTP 200 responses over the elapsed sample, including
in-flight requests that finish afterward. p99 and peak resident memory
are medians of the per-sample values. The runner verifies response
payloads and reconciles successful writes with committed rows.
