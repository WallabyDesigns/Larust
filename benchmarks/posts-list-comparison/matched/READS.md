# Historical SQLite diagnostics before the SQLx upgrade

Follow-up to the [matched comparison](README.md) on the same Windows machine.
Unless noted, each result is the median HTTP 200 count per second at 50 clients after 500
warm-up requests. Every test reads 101 rows from a fresh WAL database and
returns the same 10,177 bytes of JSON. The runner validates the rows before
and after each sample, total bytes, status codes, transport errors and WAL.
Across 77 historical samples, all 2,411,872 measured responses were HTTP 200.

## Separating the database engine from row conversion

[Four alternating rounds](engines.jsonl), five seconds per sample, five
readers. All four variants use SQLx 0.8.6.

| SQLite | Larust path | Lists/s | Range | p99 ms |
|---|---|---:|---:|---:|
| 3.46.0 | Normal ORM | 2,669 | 2,421 to 2,701 | 20.42 |
| 3.54.1 | Normal ORM | 3,613 | 3,582 to 3,645 | 15.51 |
| 3.46.0 | Typed SQL, models built after fetch | 3,797 | 3,669 to 3,859 | 14.23 |
| 3.54.1 | Typed SQL, models built after fetch | 5,001 | 4,806 to 5,035 | 11.60 |

Updating the SQLite C source alone improved the normal ORM by 35%. The
combination improved throughput by 87%. The earlier five-reader Laravel Rust
median was 6,456/s. That was a separate series, so the remaining difference
is approximate. The two apps still differ in SQLx version, pool management
and model decoding.

For this diagnostic the build script copies libsqlite3-sys 0.30.1 into
the fixture target and replaces only the SQLite amalgamation and headers
with those from 0.40.0. The Rust bindings, compile options and SQLx version
stay fixed. The Windows static mutexes use critical sections in 3.46.0
and SRW locks in 3.54.1. Several other things changed between releases,
so this comparison cannot pin the speedup on one mutex implementation.
Use a supported dependency upgrade for a release.

## What the ORM can change

Larust's [get_on](../../../crates/larust-orm/src/query_builder.rs) uses
SQLx query_as, which converts each row into a model as it arrives. On the
default path SQLx also converts each SQLite row to an AnyRow. Laravel Rust
0.2.0 collects native rows first, then allocates the model vector and reads
the rows (laravel-rust-database, src/db/query.rs and src/model/query.rs).

The [controlled decode test](decode.jsonl) compares two paths through the
same typed pool, SQL and Post::from_row implementation. Three four-second
runs each gave 2,605/s decoding inline and 3,735/s collecting rows first
(+43%). The stock ORM gave 2,678/s. Collecting first changes when the
connection can return to the pool and when SQLite values are freed.
It can increase peak memory because rows and models coexist. The
[prototype](larust/src/probe.rs) uses literal SQL for this fixed query.
It does not prove a general ORM implementation will achieve the same gain.

[Three five-second rounds](reads.jsonl) also tested common alternatives.

| Path | Lists/s | p99 ms |
|---|---:|---:|
| Normal ORM | 2,541 | 21.43 |
| Existing get_sqlite_fast | 2,627 | 20.54 |
| get_on with 1 reader | 2,926 | 19.34 |
| get_on with 2 readers | 3,453 | 16.02 |
| get_on with 5 readers | 2,615 | 21.21 |
| Typed inline, 50-row buffer | 2,612 | 20.87 |
| Typed inline, 256-row buffer | 2,512 | 21.81 |

Two readers beat five by 32% in the same get_on path. Recheck this after
changing the engine and under mixed traffic before choosing a default.
The typed shortcut and larger buffer alone gave no clear win.

## Allocation statistics and contention

The largest effect came from changing a single bundled SQLite compile
option, SQLITE_DEFAULT_MEMSTATUS=0, with the normal ORM route unchanged.
The two five-reader comparisons below are independent series, four
alternating five-second pairs each.

| Series | App | Accounting | Lists/s | p99 ms |
|---|---|---|---:|---:|
| [Larust A/B](memstatus.jsonl) | Larust | On | 2,626 | 20.73 |
| Larust A/B | Larust | Off | 16,311 | 3.63 |
| [Both off](both-off.jsonl) | Larust | Off | 15,543 | 3.70 |
| Both off | Laravel Rust | Off | 19,040 | 3.10 |

Laravel Rust led by 22.5% in the latter test. Neither framework ships with
this setting in the tested configuration. The [single-client control](single.jsonl)
gave 2,856/s versus 3,334/s in three three-second pairs, a 17% gain versus
6.21x under load.

SQLx duplicates each of the 404 values per response with sqlite3_value_dup.
SQLite normally takes a shared mutex to track allocations and frees. The
difference between one and 50 clients points to contention there. Both
frameworks use this mechanism, so accounting alone does not explain the gap.
The option affects all SQLite connections in the build. It disables SQLite
memory usage and high-water statistics and its soft and hard heap limits.
Keep it diagnostic unless applications explicitly accept those tradeoffs.

With accounting off, [three four-second rounds](tune.jsonl) gave 15,497/s
for the ORM, 16,426/s for get_sqlite_fast and 16,509/s for deferred
conversion. The last two overlap. The gains from these changes do not
simply add together.

## Recommendations at the time

1. Test a supported SQLx and SQLite upgrade on Windows and Linux with
   accounting enabled. Keep the dedicated writer.
2. Prototype deferred decoding on bounded SQLite lists. Preserve bindings,
   soft deletes and task-local pool overrides. Compare peak memory and
   p99 across 1, 25, 101 and 1,000 rows before changing the default.
3. Expose the reader count for tuning. Test mixed reads and writes on
   production-like storage before settling on a new default.

## Original Windows commands

These commands describe the pre-upgrade fixture on Larust 81462daf4a8d
with SQLx 0.8.6. The engine swap script requires the original 0.8 fixture
and lockfile. The current fixture targets 0.9.1 and already links the newer
engine. Use the [current tests](README.md) for this checkout.

Use the toolchain and runner prerequisites in the [matched setup](README.md).
Run from this directory in PowerShell 7 with both apps' locked dependencies
cached in the same Cargo registry and a fresh larust/target directory.
The build script stages copies under the benchmark target and restores
the default binaries. It does not modify the Cargo registry.

```powershell
./build-probes.ps1
python -B reads.py local-engines.jsonl --engines --cases orm deferred
python -B reads.py local-memory.jsonl --memstatus --cases orm
python -B reads.py local-both.jsonl --both-off --cases orm
python -B reads.py local-tune.jsonl --tune --rounds 3 --seconds 4 --cases orm typed deferred
python -B reads.py local-single.jsonl --memstatus --rounds 3 --seconds 3 --clients 1 --cases orm
cargo +1.99.0 build --release --locked --manifest-path larust/Cargo.toml --features read-probe
python -B reads.py local-reads.jsonl --rounds 3 --cases orm typed any1 any2 any5 direct5 buffer256
python -B reads.py local-decode.jsonl --rounds 3 --seconds 4 --cases orm direct5 deferred
python -B summarize.py local-engines.jsonl
cargo +1.99.0 build --release --locked --manifest-path larust/Cargo.toml
```

Use summarize.py on each output separately. The first reader sweep predated
the addition of the deferred route, so its binary size differs slightly.
The runner checks the build markers in the staged executables. For the
engine comparison the only lockfile change was replacing the source and
checksum for libsqlite3-sys 0.30.1 with its local copy.
