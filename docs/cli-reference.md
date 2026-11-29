---
title: CLI Reference
nav_order: 9
---

# The `xr` CLI
{: .no_toc }

`xr` is Larust's `artisan`. Every command below also works as `cargo run
-p larust-cli -- <command>` from inside the workspace checkout, if you'd
rather not install it globally (see [Installation](../getting-started/installation)).

1. TOC
{:toc}

## Project scaffolding

### `xr new [path] [--auth] [--tauri] [--features <list>] [--workspace <path>]`

Create a new app. Omit `path` for an interactive wizard that asks for
everything below one question at a time instead.

| Flag | Meaning |
|---|---|
| `--auth` | Scaffold session-based auth (User model, register/login/logout, guarded routes) |
| `--tauri` | Also scaffold `src-tauri/` (a native desktop build) - see [Deployment & Desktop Apps](../deployment-and-desktop-apps#tauri-desktop-apps) |
| `--features <a,b,c>` | Enable optional `larust-support` features: `cashier-stripe`, `db`, `passport`, `pennant`, `permissions`, `reverb`, `sanctum`, `scout`, `shield`, `sitemap`, `socialite` - see [Optional Features](../optional-features/) for what each one does |
| `--workspace <path>` | Resolve the framework's crates as local `path` dependencies against a Larust checkout instead of the default `version = "..."` dependencies against the published crates - for a contributor scaffolding against local, possibly-unpublished framework changes |

Every Larust crate is published to crates.io, so by default `xr new`
needs no checkout at all - the generated `Cargo.toml` depends on the
published crates directly. `--workspace <path>` is the explicit opt-out,
not something auto-detected from where you happen to run the command.

### `xr add tauri`

Retrofit Tauri desktop support onto an already-scaffolded app, run from
inside it - the only `xr add` target today (the other optional features
splice fixed text into `main.rs`/`routes/*.rs` only at generation time,
so retrofitting them safely onto an already-hand-edited file isn't
attempted).

## Generators (`make:*`)

| Command | Generates |
|---|---|
| `xr make:controller <Name> [--resource]` | A controller; `--resource` adds all 7 RESTful methods |
| `xr make:model <Name> [--migration]` | A model; `--migration` also writes a matching `CREATE TABLE` migration |
| `xr make:request <Name>` | A `#[derive(FormRequest)]` struct |
| `xr make:middleware <Name>` | A middleware function skeleton |
| `xr make:policy <Name> [--user <Type>]` | A `Policy<U>` impl skeleton (`--user` if your `Authenticatable` isn't `User`) |
| `xr make:factory <Name>` | A `Factory` impl skeleton for `<Name>` in `database/factories/` - see [Testing](../testing#model-factories) |
| `xr make:migration <name>` | An empty, correctly-numbered migration file |
| `xr make:command <Name>` | A named CLI command (`larust_support::console::Command`) - see [Named CLI Commands](../digging-deeper/events-queues-and-scheduling#named-cli-commands) |

## Running your app

### `xr dev [--port <port>] [--debug]`

Watches your app, rebuilds and hot-swaps it on save with zero dropped
requests, and pushes a live-reload signal to any open browser tab. Binds
the port immediately (serving a build-status page until the first build
finishes), and leaves the last known-good build running if a later one
fails. See [Your First App](../getting-started/your-first-app#iterate-with-xr-dev).

`--debug` turns on maximum-verbosity mode for that one session, without
editing `.env`: `APP_DEBUG=true` (full error detail pages instead of the
generic 404/500), `LOG_LEVEL=trace` (the most verbose logging tier this
framework supports), and `RUST_BACKTRACE=full` (full panic backtraces).
Same "explicit flag overrides `.env` for this run only" precedent
`--port` already sets for `APP_PORT`. Never use it for a real deploy -
see [Error Handling](../the-basics/error-handling#app_debug)'s own
`APP_DEBUG` warning.

{: .note }
On Windows, a rebuild can occasionally fail with `failed to remove file
...\target\debug\<name>.exe` / `Access is denied` even though nothing in
`xr dev`'s own process tree holds that file open - almost always a brief
antivirus scan of the freshly-linked binary. `xr dev` already retries a
few times automatically before reporting failure, so this is usually
invisible; see `docs/GOTCHAS.md`'s entry on it for the full story (shared
root cause with `xr upgrade`'s identical failure, and that command's
`--fix` flag).

{: .note }
`xr dev`/`xr optimize` also check, at most once a day and never blocking
your build, how big your Cargo build cache (`target/`) has gotten - past
10 GiB by default, you'll see a one-line nudge to run `xr clean`. Set
`XR_CACHE_NUDGE_THRESHOLD_GB` to change that threshold, or
`XR_SKIP_CACHE_CHECK=1` to turn the check off entirely. See `xr clean`
below for what it actually does about it.

### `xr clean [--yes] [--release-only]`

Deletes your Cargo build cache (`target/` by default, or
`CARGO_TARGET_DIR` when you've set it) to reclaim disk space - plain
`cargo clean` under the hood, so nothing is lost: your next build
regenerates it. Prompts for confirmation unless `--yes`/`-y` is given;
refuses outright (rather than silently doing nothing) if confirmation is
needed but there's no terminal to ask on, e.g. in CI.

| Flag | Meaning |
|---|---|
| `--yes`, `-y` | Skip the confirmation prompt |
| `--release-only` | Only clean release artifacts (`cargo clean --release`), leaving debug build artifacts in place - the same narrower scope `xr deploy --clean` already uses |

{: .note }
Separate from `xr deploy --clean`/`--clean-all`, which run the same
underlying `cargo clean` automatically right after a successful deploy.
`xr clean` is for running the same cleanup on your own schedule, prompted
by the size nudge above or whenever you want it, not tied to a deploy at
all.

### `xr target:share [--undo]`

Points this project's Cargo build output at a shared, per-user directory
(`%LOCALAPPDATA%\larust\shared-target` on Windows, `$XDG_STATE_HOME`
falling back to `~/.local/state/larust/shared-target` elsewhere) instead
of its own `target/`. Cargo's own build-fingerprint cache (a hash of
exact dependency version, features, rustc version, and target triple)
then reuses compiled dependency artifacts across any other project -
Larust or not - that builds into the same shared directory with a
matching dependency version/feature set, instead of each project
compiling and storing its own separate copy. A real, officially-supported
Cargo use case, not a hack.

Opt-in and per-project: run `xr target:share` in every project that
should join the shared cache. There's no machine-wide default - running
it in one project never affects any other project unless you run it
there too. `--undo` reverts to a private `target/` directory, preserving
any other settings already in the project's own `.cargo/config.toml`.

{: .warning }
Once a project shares its cache, `xr clean`/`cargo clean` there affects
*every* other project using the same shared directory, not just this
one - `xr clean` detects this and warns explicitly before deleting
anything.

### `xr build [--fresh] [--frozen]`

Builds (or rebuilds) an app's frontend assets standalone (`npm run
build`, the same step `xr deploy` runs before publishing) - a no-op if
the app has no `package.json` at all. If `node_modules/` is missing, runs
`npm install` first automatically, then builds.

| Flag | Meaning |
|---|---|
| `--fresh` | Clears Vite's dependency cache and `public/build/` first, for when a stuck build needs a clean slate |
| `--frozen` | Don't run `npm install` even if `node_modules/` is missing - fail instead, for when you manage frontend dependencies yourself (a CI step that already ran `npm ci`, a Docker layer) and want to be told clearly if that step was skipped |

### `xr route:list`

Prints every registered route (method, path, name).

### `xr command:list`

Prints every registered [named command](../digging-deeper/events-queues-and-scheduling#named-cli-commands)'s
name and description.

### `xr <your-command-name>`

Any name that does not match one of the fixed subcommands is forwarded to
your `routes/console.rs::commands()` registry. For example:

```bash
xr report:posts --format=json
```

A name matching nothing at all is a loud error, not a silent fall-through
into starting the web server.

### `xr restart`

Asks an already-running app to perform a zero-downtime restart handoff -
a new process takes over the listening socket before the old one starts
draining, so in-flight requests finish and no new connection is ever
refused.

### `xr list`

Lists every `xr dev` session currently running on this machine - PID, app
name, port, uptime, and directory. Useful once you've got more than one
app's `xr dev` going at the same time and need to tell them apart.

### `xr kill [--id <pid>] [--all]`

Stops the `xr dev` session tied to the current directory: sends the
currently-running server the same graceful `STOP` signal `xr dev`'s own
Ctrl+C handler uses, then ends the `xr dev` watcher process itself. With
`--id <pid>` (the id `xr list` prints), stops a specific session instead,
regardless of which directory you run it from.

`--all` stops every other running `xr` process on the machine outright -
not just ones `xr list` knows about. `xr list`/`--id` only ever find a
session that successfully registered itself at startup; something else
entirely (a different terminal's still-open `xr dev`, a hung `xr deploy
--run`, any other stray `xr` invocation) can still be holding the
installed `xr` binary open with nothing in `xr list` to explain it -
exactly the situation that leaves `xr upgrade` failing with a confusing
"Access is denied" on Windows and no obvious way to resolve it. `--all`
finds those by executable name directly from the OS process list instead
of relying on that registry, gracefully stopping any served app it
recognizes along the way and forcefully terminating everything else.

## Database

### `xr migrate`

Runs every pending migration in `database/migrations/`, in order.

### `xr migrate:fresh [--seed]`

Drops every table (except the framework's own `sessions` table) and
reapplies every migration from scratch - the honest alternative to a
rollback this framework can't actually offer (migrations have no
`down()`). See [Migrations & the Query Builder](../database/migrations-and-query-builder#no-rollback---xr-migratefresh-instead).
`--seed` also runs `database/seeders` afterward.

### `xr db:seed`

Runs `database/seeders::run()` against the current database - see
[Testing](../testing#databaseseeders).

### `xr db:list` / `xr db:get <key>` / `xr db:put <key> <value>` / `xr db:forget <key>`

Manage the embedded key-value store from the command line (requires the
`db` optional feature). `db:put`'s value is parsed as JSON when possible
(numbers, booleans, quoted strings), otherwise stored as a plain string.

## Background work

### `xr queue:work`

Starts a worker that claims and processes queued jobs until stopped. See
[Events, Queues, Scheduling & Commands](../digging-deeper/events-queues-and-scheduling#queues).

### `xr schedule:work`

Runs due scheduled tasks once a second until stopped.

{: .warning }
Not safe to run as more than one process against the same app, unless a
task explicitly opts into `.on_one_server()`. See [Task
Scheduling](../digging-deeper/events-queues-and-scheduling#task-scheduling).

## Deployment & lifecycle

### `xr optimize [--frozen]`

Builds production artifacts without publishing or restarting an app: frontend
assets when the app has a `package.json` pipeline (installing missing
`node_modules/` first, same as `xr build`), then Cargo's optimized
release binary. Larust compiles routes, templates, and framework code ahead of
time, so there is no mutable runtime code cache to generate; this is the safe
Rust equivalent of Laravel's optimization prebuild. Use it in CI or before a
deploy, then run `xr deploy` when you are ready to publish. `--frozen` has
the same meaning as `xr build --frozen` - useful here specifically since
this command is the one most likely to run inside CI, where a pipeline
with its own separate install step wants to be told clearly if that step
was skipped.

### `xr deploy [--run] [--service] [--clean | --clean-all] [--frozen]`

Builds and publishes a release according to `DEPLOY_TYPE` (`.env`, `"web"`
by default): `cargo build --release`, publish to `storage/releases/`,
then the same zero-downtime restart handoff `xr restart` uses against
whatever's already running. `DEPLOY_TYPE=app` instead runs `cargo tauri
build` from `src-tauri/`. `--run` cold-starts the freshly published
release in the background if nothing is currently running to hand off to
(the very first deploy) - no effect otherwise. `--service` does the same,
but via `xr service:install` (a real systemd unit) instead of a bare
background process - crash- and reboot-safe from the first deploy, no
separate step needed; wins over `--run` if both are given.

`--clean` runs `cargo clean --release` only after a successful web deployment,
preserving published releases and development caches. `--clean-all` runs
plain `cargo clean` instead, removing debug dependencies and all other Cargo
target artifacts too. Choose one flag. The next deploy rebuilds dependencies;
`--clean-all` also forces development rebuilds. Neither reduces peak build
space or clears `node_modules/`/Cargo downloads. Shared target directories
share cleanup too. Desktop deployments reject both flags to preserve bundles.
Cleanup errors report failure without rolling back the published release. See
[Deployment & Desktop Apps](../deployment-and-desktop-apps).

Like `xr build`, missing frontend dependencies are installed automatically
(`npm install`) before the frontend asset build - `--frozen` turns that
off, failing instead if `node_modules/` is missing, for a deploy pipeline
that manages `npm install` as its own separate, auditable step.

If you pass neither `--clean` nor `--clean-all` and `xr deploy` is running
in a real interactive terminal, it asks whether to clean up afterward
instead of assuming no - answer either way, same effect as having passed
the flag. Running from a script, CI, or anywhere else without a real
terminal attached skips the question entirely and behaves exactly as
before (no cleaning).

### `xr run`

Starts the currently-published release (`storage/releases/current`,
written by `xr deploy`) if nothing is already listening on the app's own
port - a no-op, not an error, if something already is. For an `xr deploy`
run without `--run`/`--service` (publishing and starting as separate,
independently-auditable steps), or for starting a release back up after
it was stopped (`xr kill`, a crash with no `xr service:install` in place)
with no rebuild or republish involved. Errors clearly if nothing has been
published yet ("run `xr deploy` first").

### `xr service:install` / `xr service:uninstall`

Registers (or unregisters) the app as a `systemd` service - Linux only -
so it restarts on an actual crash and starts automatically on boot,
closing the gap `xr deploy --run` alone leaves open (it starts the app
once; nothing ties it to a reboot). Run from the app's own directory, on
the machine serving it, after at least one `xr deploy` - or skip this as
its own step and just pass `--service` to `xr deploy` directly. See
[Deployment &
Desktop Apps](../deployment-and-desktop-apps#surviving-a-crash-or-a-reboot)
for why this uses `Restart=on-failure`, not `Restart=always`.

`xr service:install --simple <binary path>` registers a minimal
deployment instead - just a compiled binary and an `.env` file, with no
`xr deploy`-managed `storage/releases/current` to point at. Run it from
wherever the binary and `.env` actually live; see [Deployment & Desktop
Apps](../deployment-and-desktop-apps#registering-a-minimal-deployment-with-systemd)
for what it generates and why it also sets `LARUST_APP_ROOT` in the
unit file.

### `xr upgrade [--force] [--legacy] [--stop-running] [--fix]`

Upgrades the `xr` binary itself (not your app - see `xr update` for
that). By default, reinstalls `larust-cli` from crates.io (`cargo
install larust-cli`) - matching an `xr` you got via `cargo install
larust-cli` in the first place. `--force` reinstalls unconditionally
(`cargo install larust-cli --force`), even if you're already on the
latest version; without it, `cargo install` already upgrades on its own
whenever a newer version exists, and no-ops otherwise.

If another running `xr` process is holding the installed binary open,
`cargo install`'s own last step (replacing that binary) fails with
"Access is denied" on Windows - even when `xr list` shows nothing
running, since that only ever tracks `xr dev` sessions that registered
themselves successfully, not every `xr` invocation. `xr upgrade` checks
for this upfront and refuses with a clear message naming the pids
involved; pass `--stop-running` to have it stop them itself first (the
same mechanism as `xr kill --all`) and then proceed.

{: .note }
That same "Access is denied" can also show up with no other `xr`
process involved at all - most often Windows Defender (or another
antivirus/EDR product) briefly locking the freshly-built `.exe` while it
scans it. `xr upgrade` already retries automatically a few times before
giving up. If it still fails, `--fix` excludes `.cargo\bin` from
Windows Defender's real-time scanning (needs an elevated/Administrator
shell - if `xr` isn't already running as one, it prints the exact
`Add-MpPreference` command to run yourself) and retries once more.
Windows-only; a no-op anywhere else.

{: .note }
Separately, on Windows, `xr upgrade` is always replacing the exact
binary currently running it - a different situation from the antivirus
case above, since Windows allows renaming a running executable but never
overwriting one in place, and this lock never clears on its own the way
a scan does. `xr upgrade` handles this automatically (moves itself aside
first, restoring it if `cargo install` fails for any other reason) - not
something you need to do anything differently for, just worth knowing if
you're ever curious why a stray `xr.exe.old` shows up next to your real
`xr.exe` after an upgrade (safe to delete; nothing looks for it).

{: .note }
If `xr upgrade` fails outright with none of the above happening - no
retry, no mention of `--fix` - the installed `xr` itself predates this
retry/`--fix` logic and can't apply a fix it doesn't contain. Run `cargo
install larust-cli --force` directly, once, to bootstrap onto a version
that has it; see `docs/GOTCHAS.md`'s entry on this for the full
reasoning.

`--legacy` switches to the original mechanism instead, for an `xr` built
from a real Larust checkout (`install.sh`/`install.ps1`/`cargo install
--path`): fetches, fast-forwards the current branch only if there are
new upstream commits, then reinstalls from that checkout. Does nothing
if already up to date. `--force` in this mode skips the freshness check
and just reinstalls from the checkout's current state - the "repair"
equivalent of re-running `install.sh`/`install.ps1`.

"The checkout it was built from" (used only in `--legacy` mode) is baked
into the binary at `cargo install --path` time, which won't be right
forever - a moved checkout, an `xr` binary shared across machines, or a
deployment whose layout never matches wherever it happened to get
built. Set `LARUST_CHECKOUT_ROOT` (a real environment variable, or a
line in a `.env` file in whatever directory you run `xr upgrade
--legacy` from) to point it somewhere else without rebuilding `xr`
itself.

### `xr update`

Updates the current *app's* Cargo dependencies within their declared
version constraints (`composer update`'s equivalent) - not `xr` itself.

### `xr release [--major|--minor|--patch]`

Prepares a release of the current app - a thin front-end over plain
`git`, the same shape `xr audit`/`xr update` already use over `cargo
audit`/`cargo update`. Refuses to run with an unclean working tree.
With a bump flag, rewrites `Cargo.toml`'s `[package]` version (`X.Y.Z`
only - no pre-release/build-metadata handling) and commits that change
as `chore: release vX.Y.Z`; with no flag, tags whatever version is
already there. Builds release notes from every commit since the last
tag (grouped by this repo's own commit-type convention - `feat`/`fix`/
`refactor`/`perf`/`docs`/`test`/`ci`/`chore`; anything else lands under
"Other" rather than being dropped), then creates a local, annotated
`vX.Y.Z` tag with those notes as its message.

**Never pushes anything, and never deploys anything.** Prints the exact
`git push && git push origin vX.Y.Z` to run yourself when ready, plus a
reminder that `xr deploy` on the server is still the separate next step
- this command only prepares the tag. Wiring a server to deploy
automatically on push (a bare git remote + `post-receive` hook) is a
separate, already-well-understood pattern this doesn't attempt to
reinvent - see [Deployment & Desktop Apps](../deployment-and-desktop-apps).

### `xr audit`

Runs `cargo-audit` over the resolved workspace lockfile, checking for
known security advisories.

## Converting an existing Laravel app

### `xr convert <path> --out <dir> [--workspace <path>]`

Converts a whole Laravel app into a fresh, empty `<dir>` - refuses to run
if `<dir>` already exists and isn't empty (no incremental/merge support;
re-running on an already-converted, hand-edited project needs a new
directory). See [Converting a Laravel App](../converting-a-laravel-app).

Like `xr new`, the generated app depends on the published crates.io
crates by default - `--workspace <path>` is the same contributor-only
opt-out, resolving local `path` dependencies against a Larust checkout
instead.

### `xr convert --file <blade-path> --destination <xr-path>`

Re-converts a single `.blade.php` template in isolation (overwriting
`<xr-path>` if it exists) - for pulling one template through a converter
fix without redoing the whole project.

## Next

[Testing](../testing) covers `TestClient` and the rest of `larust-testing`.
