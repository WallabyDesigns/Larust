![Larust logo](assets/logo.png)

# Larust

[![larust-core downloads](https://img.shields.io/crates/d/larust-core.svg)](https://crates.io/crates/larust-core)

A Laravel-shaped web framework for Rust. Larust gives Laravel developers a
familiar application structure—routing, validation, templates, an ORM, and
`xr` CLI commands, while keeping the underlying application ordinary,
compiled, type-checked Rust built on Axum, sqlx, and tower-sessions.

*Larust is an independent, community project inspired by Laravel's design.
It is not affiliated with, endorsed by, or sponsored by Laravel LLC,
Taylor Otwell, or the Laravel project.*

**[Website](https://larust.dev)** · **[Documentation](https://docs.larust.dev/)** · **[First app guide](docs/getting-started/your-first-app.md)**

Every Larust crate is published to crates.io, including `xr` itself -
`cargo install larust-cli` gets you a working CLI with no clone needed,
and `xr new`/`xr convert` generate apps that depend on the published
crates directly, no checkout required either.

## Status

**v0.6.0 is the current development line.** The framework includes the core
web stack, authentication, migrations and relationships, queues and
scheduling, named console commands, optional integrations, and a Laravel
conversion tool. See [MILESTONES.md](MILESTONES.md) for the development history
and [rust-laravel.md](rust-laravel.md) for the original design rationale and
Laravel-to-Rust comparisons.

## Quick start

### 1. Install `xr`

```bash
cargo install larust-cli
```

That's it - no clone required. Contributing to Larust itself, or want
`xr new`/`xr convert` to scaffold against local, unreleased framework
changes instead of the published crates? Clone the repo and use
`./install.sh`/`.\install.ps1` plus `--workspace <path>` instead - see
[Installation](docs/getting-started/installation.md).

### 2. Create and run an app

```bash
xr new myapp --auth
cd myapp
xr migrate
xr dev
```

Open <http://127.0.0.1:34187>. `--auth` adds a User model, registration,
login/logout, and auth/guest route protection; omit it for a smaller starting
point.

### 3. Explore the CLI

From an app directory, `xr` handles framework tasks and forwards named commands
you register in `routes/console.rs` to the application itself:

```bash
xr route:list
xr make:controller CommentController --resource
xr make:model Category --migration
```

This repository's own bundled reference app includes a real named
command - from a clone of this repo (not the app you just scaffolded):

```bash
cd examples/blog
xr command:list
xr report:posts
```

For the complete command reference—including deployment, background work,
database utilities, and app-defined commands—see [The `xr` CLI](docs/cli-reference.md).

### Without a global `xr` install

From a Larust checkout, run framework commands through Cargo instead:

```bash
cargo run -p larust-cli -- new myapp --auth
```

Inside a generated app, its own binary accepts the same app-facing commands:

```bash
cargo run -- migrate
cargo run -- route:list
cargo run
```

## Learn Larust

| If you want to… | Start here |
|---|---|
| Build your first application | [Your First App](docs/getting-started/your-first-app.md) |
| Follow one feature end to end | [Build a Posts Feature](docs/getting-started/build-a-posts-feature.md) |
| Find a framework capability | [Documentation index](docs/index.md) |
| Compare Larust with Laravel | [Coming from Laravel](docs/coming-from-laravel.md) |
| Understand the internal design | [Architecture](docs/ARCHITECTURE.md) |

`examples/blog` is the reference app. It demonstrates auth, a `Post` model
that belongs to its author, CSRF-protected forms, session flash messages, route
model binding, and a custom console command.

**Editor support**: [Larust Blade](https://marketplace.visualstudio.com/items?itemName=WallabyDesigns.vscode-larust)
on the VS Code Marketplace (also on
[Open VSX](https://open-vsx.org/extension/WallabyDesigns/vscode-larust)
for VSCodium/Cursor) gives `.blade.xr` templates real syntax
highlighting (directives, `{{ }}`/`{!! !!}` interpolation, `<Image>`/
`<wire:>`/`<resource:>` tags) and embedded Rust highlighting - `code
--install-extension WallabyDesigns.vscode-larust` (or `codium
--install-extension WallabyDesigns.vscode-larust`), or see
[`editors/vscode-larust/`](editors/vscode-larust/) for details and
building from source.

## Benchmark: Larust vs. Laravel Rust

Laravel released an official Rust framework in beta on December 1, 2026
(`laravel new --rust`, also built on Axum/Tokio/sqlx). On December 2, 2026 we
built two minimal, equivalent apps - a `Post` model, a SQLite-backed `GET
/posts` list endpoint, and a `POST /posts` create endpoint - and load-tested
both with [`oha`](https://github.com/hatoo/oha) (`-z 15s -c 50`: 50
concurrent connections sustained for 15 seconds), one phase at a time on the
same machine. Both apps used release builds with matched `[profile.release]`
settings (`lto = "thin"`, `strip = "symbols"`, `incremental = false`) and
trimmed Cargo features (Laravel Rust's default `redis`/`sqs`/Postgres
features dropped to just `database-sqlite`, matching Larust's own minimal
default), seeded with 101 equal rows before each run.

An early `GET /posts` result briefly favored Laravel Rust, which led to a
deep investigation: disabling this framework's WAL mode, which should have
closed the gap if WAL's reader overhead were the cause, instead made
`demo`'s real `/posts` page roughly **3x slower**, not faster. The actual
cause, confirmed via direct SQL tracing: `@wire(...)` components write a
session row on *every* full-page load, by design - and with
`SESSION_DRIVER` defaulting to `"database"`, that write went through the
same single-writer-connection SQLite pool the app's own data lives in. WAL
was never the problem; it was the only thing keeping that write from
blocking every concurrent reader outright. **Fixed:** `xr new`/`xr convert`
now default `session_driver` to `"file"` for SQLite apps specifically
(MySQL/Postgres keep `"database"` - a real concurrent-writer story, not a
capped single connection). Laravel Rust ships the identical `"database"`
default and the identical `sessions` table shape, and pays the same cost on
its own web router - this isn't a framework-specific flaw. Full write-up:
[`docs/GOTCHAS.md`](docs/GOTCHAS.md).

The original `GET /posts` comparison used a now-deleted throwaway harness
and can't be re-verified, so it isn't reported below. In its place: a lean,
apples-to-apples re-test built after the fix above - a bare
`Post::query().get()` through each framework's own session-free API router,
confirmed via SQL tracing to touch nothing but `SELECT * FROM posts` on
either side. The `POST` result is unrelated to that investigation and
stands as originally measured.

| Workload | Framework | Req/s | Avg latency | p99 | p99.9 | Errors |
|---|---|---|---|---|---|---|
| `GET /posts` (lean, 101 rows) | **Larust** | ~80,875 | 0.6 ms | - | - | 0 |
| `GET /posts` (lean, 101 rows) | Laravel Rust | ~3,025 | 16.5 ms | - | - | 0 |
| `POST /posts` (create) | **Larust** | 337 | 148.9 ms | 158.3 ms | 161.2 ms | 0 |
| `POST /posts` (create) | Laravel Rust | 98 | 506.4 ms | 5.18 s | 7.59 s | 14 HTTP 500s + 50 client timeouts |

Release-build binary size (matched profiles): **Larust 15.1 MiB** vs.
Laravel Rust 31.0 MiB.

**Caveats, read before drawing conclusions:**

- Single machine, no process isolation, one 15-second run per phase - this is
  directional, not a rigorous statistical benchmark.
- Laravel Rust is a one-day-old public beta; Larust has had substantially
  more tuning. This is not a maturity-matched comparison.
- `GET /posts` above is a narrow, fully-verified result (no session/CSRF/
  cache middleware on either side), not a full-app benchmark - a full-app
  comparison would need its own matched methodology on both sides to mean
  anything. See
  [`benchmarks/posts-list-comparison/README.md`](benchmarks/posts-list-comparison/README.md)
  for the full methodology and the source files needed to reproduce both
  sides.
- The `POST` gap traces to one concrete design choice, not a general speed
  difference: under 50-way concurrent writes, Laravel Rust's SQLite pool
  permits concurrent writer connections and hits SQLite's own single-writer
  limit (`(code: 5) database is locked`) once its busy-timeout expires.
  Larust's ORM pool uses a single dedicated SQLite writer connection
  specifically to avoid this failure mode - the numbers above reflect that
  one architectural decision, not a verdict on either framework overall.

## Repository layout

```text
crates/
├── larust-core, larust-http, larust-orm, larust-validation, larust-view
│   Foundation: application bootstrap, routing, persistence, validation, views
├── larust-auth, larust-cache, larust-console, larust-db, larust-events
│   Application services: auth, cache, commands, key-value storage, events
├── larust-mail, larust-notifications, larust-queue, larust-scheduler
│   Background and communication services
├── larust-live, larust-spa, larust-reverb, larust-storage
│   Interactive UI, real-time, and file-storage capabilities
├── larust-passport, larust-permissions, larust-sanctum, larust-shield, larust-socialite
│   Optional security and identity integrations
├── larust-pennant, larust-scout
│   Optional feature flags and full-text search
├── larust-cashier-stripe
│   Optional subscription billing - Stripe backend of the Cashier umbrella
├── larust-cli, larust-convert, larust-testing, larust-support
│   Tooling, Laravel conversion, testing, and generated-app facade
└── …additional focused crates for language support, repositories, sitemaps,
   SQL Server, and procedural macros
examples/
└── blog  Reference application exercising Larust end to end
demo/     Standalone demonstration application
```

Generated apps depend directly on **`larust-core`**, **`larust-http`**,
**`larust-support`**, **`tokio`**, and **`sqlx`**. `larust-support` exposes the
rest of Larust's application-facing API; [the architecture guide](docs/ARCHITECTURE.md)
explains why `sqlx` remains a direct dependency.

## Verify and contribute

```bash
cargo build --workspace
cargo test --workspace
cargo clippy --workspace -- -D warnings
cargo fmt --check
```

Enable the repository's pre-push hook once to run the same fast compile gate
used first in CI:

```bash
git config core.hooksPath .githooks
```

The hook runs `cargo check --workspace --all-targets --locked`. See
[CONTRIBUTING.md](CONTRIBUTING.md) for contribution guidance,
[SECURITY.md](SECURITY.md) for security reports, and
[CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) for community expectations.

## Acknowledgement

AI models were used to assist documentation as they are far better at documentation than I am. 

## License

Licensed under the [Apache License, Version 2.0](LICENSE).
