# `GET /posts` comparison: Larust vs. Laravel Rust

Backs the "Benchmark: Larust vs. Laravel Rust" section of the top-level
[`README.md`](../../README.md). An early `GET /posts` comparison briefly
favored Laravel Rust; that result used a now-deleted throwaway harness and
can't be re-verified, so the main README no longer reports it. Chasing
*why* it happened, though, found and fixed a real, severe bug unrelated to
that number - see [`docs/GOTCHAS.md`](../../docs/GOTCHAS.md) and
`demo/config/app.rs`'s own comment for the fix. This directory holds the
lean, apples-to-apples re-test built after that fix, isolating just the
database read with no session/CSRF/cache middleware on either side - see
Results below.

## What was found

Both frameworks default `SESSION_DRIVER` to `"database"`. On Larust, every
full-page load of a `@wire(...)` component (Livewire-style reactive
component) writes a row to the `sessions` table *by design* - confirmed
directly in `larust-live`'s own `state.rs`: "Every full-page GET through
an `@wire(...)` mount point creates a brand-new entry... not a bug." That
write goes through the same single-writer-connection SQLite pool the
app's own data lives in (`larust_orm::pool()` caps SQLite at 1 writer
connection, specifically to avoid a worse failure mode - see the main
README's `POST /posts` caveat). Measured directly on `demo`'s real
`/posts` page:

| Session driver | Journal mode | req/s |
|---|---|---|
| `database` (prior default) | WAL | ~95.7 |
| `database` (prior default) | rollback-journal | ~30.2 |
| `file` (new default) | WAL | ~1,385 |
| `file` (new default) | rollback-journal | ~1,412 |

Once the session write is gone, journal mode stops mattering at all - the
two `file`-driver rows land within noise of each other, exactly as
expected once there's no write on this path to contend with reads. The
fix: `xr new`/`xr convert` now default `session_driver` to `"file"` for
SQLite apps specifically (MySQL/Postgres keep `"database"` - they have a
real concurrent-writer story, not a single `max_connections`-capped SQLite
pool). See `crates/larust-cli/src/scaffold.rs`'s `config_app_rs` and
`crates/larust-cli/src/convert.rs`'s `convert_config` for the actual
change, and their respective test modules for the regression tests.

Laravel Rust has the identical default and the identical schema
(a Laravel-convention `sessions` table, confirmed in its own scaffolded
migration) - traced directly: even its CSRF-protected web router's plain
404 fallback page writes a session row on every request. Neither
framework is special here; this just happened to surface first on
Larust's side because `demo`'s `/posts` page uses a Wire component.

## This directory's files

- `laravel-rust/` - the five files actually written for the Laravel Rust
  side of the lean comparison (a `Post` model, its migration, the sqlite
  connection config, and the `GET /posts` route). These are a patch on
  top of a fresh scaffold, not a standalone project - see Reproducing
  below.
- `seed_posts.py` - seeds 101 identical `posts` rows into either side's
  database (schemas differ slightly - Larust's demo `posts` table has no
  timestamp columns; this directory's Laravel Rust migration adds them,
  matching that framework's own convention).

The Larust side of the comparison needs no new files: it's the `GET
/api/posts` route already committed in [`demo/routes/api.rs`](../../demo/routes/api.rs)
(with its local `PostJson` DTO, since `Post` itself has no `Serialize`
impl - the real model isn't JSON-shaped by default, so this benchmark
route carries its own minimal projection rather than adding one to the
production model for its sake).

## Reproducing

### Larust side

```bash
cd demo
cargo build --release
python ../benchmarks/posts-list-comparison/seed_posts.py database/database.sqlite --schema larust
./../target/release/demo migrate   # if not already migrated
./../target/release/demo            # serves on APP_PORT (34187 by default)
oha -z 15s -c 50 --no-tui http://127.0.0.1:34187/api/posts
```

### Laravel Rust side

Requires the official Laravel installer with Rust support
(`laravel new <name> --rust` - see <https://laravel.com>). From a fresh
scaffold:

```bash
laravel new bench-laravel-rust --rust
cd bench-laravel-rust
# Copy this directory's laravel-rust/ files over the matching paths:
#   Cargo.toml, src/config/database.rs, src/models/post.rs,
#   src/models/mod.rs, src/routes/api.rs,
#   database/migrations/0001_01_01_000003_create_posts_table.rs
# Then in .env, change:
#   DB_CONNECTION=sqlite
#   DATABASE_URL=sqlite://database/database.sqlite?mode=rwc
cargo build --release
./target/release/bench-laravel-rust migrate --no-interaction
./target/release/bench-laravel-rust db:seed --no-interaction   # creates user id=1
python ../benchmarks/posts-list-comparison/seed_posts.py database/database.sqlite --schema laravel-rust
./target/release/bench-laravel-rust serve --no-interaction   # serves on :8000
oha -z 15s -c 50 --no-tui http://127.0.0.1:8000/api/posts
```

## Results

Same machine, same 101-row dataset, `oha -z 15s -c 50`, back-to-back, no
session/CSRF/cache middleware on either route (confirmed via SQL tracing
- each side's log shows exactly one query per request: `SELECT * FROM
posts`, nothing else):

| Framework | Run 1 | Run 2 | Avg |
|---|---|---|---|
| **Larust** | 80,247 req/s | 81,504 req/s | **~80,875** |
| Laravel Rust | 3,005 req/s | 3,046 req/s | **~3,025** |

**Read this carefully before drawing conclusions:**

- This is a narrow, fully-verified result (a bare database read, no
  session/CSRF/cache middleware on either side) - not a replacement for a
  full-app `GET /posts` benchmark, which would need its own matched
  methodology on both sides to mean anything. The early comparison that
  prompted this investigation used a now-deleted throwaway harness and
  can't be re-verified, so there's nothing to directly confirm or refute
  it against.
- Single machine, two 15-second runs per side, no process isolation -
  directional, not a rigorous statistical benchmark, same caveat the main
  README's own benchmark carries.
- Laravel Rust is a very recent public release; Larust has had
  substantially more tuning. Not a maturity-matched comparison.
