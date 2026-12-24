# Historical posts comparison

**The original read throughput is withdrawn.** The demo route can return
HTTP 429 after 60 requests. The original data lacks the status counts needed
to determine how many responses contained posts. See the [current
benchmark results](../README.md) for the latest comparison and runner.
The current suites include a [SQLite list-size sweep](../README.md#sqlite-list-size-on-windows),
[PostgreSQL and MariaDB lists](matched/README.md#postgresql-and-mariadb),
and [MariaDB single-row writes](../README.md#mariadb-single-row-group-commit).

## What was found

Both frameworks default `SESSION_DRIVER` to `"database"`. On Larust, every
full-page load of a `@wire(...)` component (Livewire-style reactive
component) writes a row to the `sessions` table *by design* - confirmed
directly in `larust-live`'s own `state.rs`: "Every full-page GET through
an `@wire(...)` mount point creates a brand-new entry... not a bug." That
write goes through the same single-writer-connection SQLite pool the
app's own data lives in (`larust_orm::pool()` caps SQLite at 1 writer
connection, specifically to avoid a worse failure mode - see the
matched benchmark's write results). Measured directly on `demo`'s real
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

## Historical request counts

These are the original tool outputs, retained for context. The response
status counts and successful read throughput could not be recovered.

| Framework | Run 1 | Run 2 | Average |
|---|---:|---:|---:|
| Larust | 80,247 req/s | 81,504 req/s | ~80,875 req/s |
| Laravel Rust | 3,005 req/s | 3,046 req/s | ~3,025 req/s |
