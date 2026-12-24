use larust_core::AppError;
use sqlx::any::{AnyConnectOptions, AnyPoolOptions};
use sqlx::AnyPool;
use std::future::Future;
use std::str::FromStr;
use std::sync::OnceLock;
use std::time::Duration;

const SERVER_POOL_PING_AFTER: Duration = Duration::from_secs(30);
const MYSQL_ANSI_QUOTES: &str = "SET SESSION sql_mode = CONCAT(@@sql_mode, ',ANSI_QUOTES')";

async fn check_server_connection(
    connection: &mut impl sqlx::Connection,
    idle_for: Duration,
) -> sqlx::Result<bool> {
    if idle_for >= SERVER_POOL_PING_AFTER {
        connection.ping().await?;
    }
    Ok(true)
}

/// Open connections only when a model list uses native SQLite rows.
#[cfg(feature = "sqlite")]
static SQLITE_FAST_POOL: OnceLock<sqlx::SqlitePool> = OnceLock::new();

#[cfg(feature = "sqlite")]
struct SqliteWorkerOptions {
    path: std::path::PathBuf,
    readers: usize,
    pool: tokio::sync::OnceCell<Option<crate::sqlite_reads::SqliteReadPool>>,
}

#[cfg(feature = "sqlite")]
static SQLITE_WORKERS: OnceLock<SqliteWorkerOptions> = OnceLock::new();

#[cfg(feature = "sqlite")]
pub(crate) async fn sqlite_read_workers() -> Option<&'static crate::sqlite_reads::SqliteReadPool> {
    if POOL_OVERRIDE.try_with(|_| ()).is_ok() {
        return None;
    }
    let options = SQLITE_WORKERS.get()?;
    options
        .pool
        .get_or_init(|| async {
            match crate::sqlite_reads::SqliteReadPool::open(&options.path, options.readers).await {
                Ok(pool) => Some(pool),
                Err(error) => {
                    tracing::warn!(%error, "using the SQLx SQLite reader pool");
                    None
                }
            }
        })
        .await
        .as_ref()
}

#[cfg(feature = "sqlite")]
pub(crate) fn sqlite_fast_pool() -> Option<&'static sqlx::SqlitePool> {
    // Never escape a test transaction or application-scoped pool.
    if POOL_OVERRIDE.try_with(|_| ()).is_ok() {
        return None;
    }
    SQLITE_FAST_POOL.get()
}

static POOL: OnceLock<AnyPool> = OnceLock::new();
#[cfg(feature = "mysql")]
static MYSQL_READ_POOL: OnceLock<crate::server_reads::ReadPool<sqlx::MySql>> = OnceLock::new();
#[cfg(feature = "postgres")]
static POSTGRES_READ_POOL: OnceLock<crate::server_reads::ReadPool<sqlx::Postgres>> =
    OnceLock::new();
/// SQLite only - see [`read_pool`]'s own doc comment. `None` for every
/// other backend, and for SQLite before [`connect`] has run.
static READ_POOL: OnceLock<AnyPool> = OnceLock::new();
static BACKEND: OnceLock<Backend> = OnceLock::new();
static GROUP_WRITER: OnceLock<crate::group_commit::GroupWriter> = OnceLock::new();

#[cfg(feature = "mysql")]
pub(crate) fn mysql_read_pool() -> Option<&'static crate::server_reads::ReadPool<sqlx::MySql>> {
    if POOL_OVERRIDE.try_with(|_| ()).is_ok() || POOL.get()?.is_closed() {
        return None;
    }
    MYSQL_READ_POOL.get()
}

#[cfg(feature = "postgres")]
pub(crate) fn postgres_read_pool() -> Option<&'static crate::server_reads::ReadPool<sqlx::Postgres>>
{
    if POOL_OVERRIDE.try_with(|_| ()).is_ok() || POOL.get()?.is_closed() {
        return None;
    }
    POSTGRES_READ_POOL.get()
}

pub(crate) fn group_writer() -> Option<&'static crate::group_commit::GroupWriter> {
    if POOL_OVERRIDE.try_with(|_| ()).is_ok() {
        return None;
    }
    GROUP_WRITER.get()
}

enum GroupCommit {
    Disabled,
    Enabled,
    Adaptive,
}

fn group_commit_mode(backend: Backend) -> Result<GroupCommit, AppError> {
    let key = match backend {
        Backend::Sqlite => "DB_SQLITE_GROUP_COMMIT",
        Backend::MySql => "DB_MYSQL_GROUP_COMMIT",
        Backend::Postgres => return Ok(GroupCommit::Disabled),
    };
    match std::env::var(key).as_deref() {
        Ok("true" | "1") => Ok(GroupCommit::Enabled),
        Ok("adaptive") => Ok(GroupCommit::Adaptive),
        Ok("false" | "0") | Err(std::env::VarError::NotPresent) => Ok(GroupCommit::Disabled),
        _ => Err(AppError::Config(Box::new(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{key} must be true, false, or adaptive"),
        )))),
    }
}

fn reader_limit(value: Option<&str>) -> Result<u32, AppError> {
    match value {
        None => Ok(5),
        Some(raw) => raw
            .parse::<u32>()
            .ok()
            .filter(|n| (1..=1024).contains(n))
            .ok_or_else(|| {
                AppError::Config(Box::new(std::io::Error::other(
                    "DB_SQLITE_READERS must be an integer between 1 and 1024",
                )))
            }),
    }
}

#[cfg(any(feature = "mysql", feature = "postgres"))]
fn server_reader_limit(value: Option<&str>) -> Result<u32, AppError> {
    match value {
        None => Ok(10),
        Some(raw) => raw
            .parse::<u32>()
            .ok()
            .filter(|n| *n <= 1024)
            .ok_or_else(|| {
                AppError::Config(Box::new(std::io::Error::other(
                    "DB_SERVER_READERS must be an integer between 0 and 1024",
                )))
            }),
    }
}

/// Which real database engine `DATABASE_URL` selected - set once, inside
/// [`connect`], by reading the URL's own scheme (`sqlite://` vs
/// `mysql://`). `larust-orm` deliberately doesn't ask `sqlx` this
/// (`sqlx::any::AnyKind` is `#[deprecated = "not used or returned by any
/// API"]` in 0.8) - it already knows the answer the moment it parses the
/// URL to connect, so it just remembers it.
///
/// Every other framework crate that needs to emit backend-specific SQL
/// (an `AUTOINCREMENT` vs `AUTO_INCREMENT` `CREATE TABLE`, `INSERT OR
/// IGNORE` vs `INSERT IGNORE`, ...) branches on [`backend`] rather than
/// each reimplementing its own detection - see
/// `larust-permissions`/`larust-sanctum`/`larust-notifications`/
/// `larust-queue`/`larust-cache` for the pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    Sqlite,
    MySql,
    Postgres,
}

tokio::task_local! {
    /// Set only by `larust_testing::test_transaction` (via
    /// `with_pool_override`) - everywhere else this is simply never set,
    /// and `pool()` falls through to the process-wide `POOL` exactly as
    /// before. Task-local, not process-wide: unlike `POOL` itself, this
    /// doesn't need "first writer wins" semantics, since each test that
    /// uses it sets its own value in its own task, isolated from every
    /// other task doing the same thing concurrently.
    static POOL_OVERRIDE: &'static AnyPool;
    /// The pool-override's own backend - always scoped together with
    /// [`POOL_OVERRIDE`] by [`with_pool_override`], never independently.
    /// Closes a real correctness gap `POOL_OVERRIDE` alone didn't: before
    /// this existed, [`backend`] always answered from the process-wide
    /// [`BACKEND`] `OnceLock` regardless of which pool a given task was
    /// actually routed to via `POOL_OVERRIDE` - harmless as long as every
    /// `with_pool_override` call in a process happens to use the *same*
    /// backend `BACKEND` was first set to (true of every caller today,
    /// `test_transaction`'s own `connect_isolated` is SQLite-only), but a
    /// real, silent-wrong-SQL bug waiting for the first caller that
    /// doesn't - e.g. a future desktop-app DB-embed flow overriding to a
    /// different backend than whatever the app's own `connect()` first
    /// established. Found and documented, not yet exercised by a real
    /// caller before this fix - closed proactively rather than waiting for
    /// it to actually break something.
    static BACKEND_OVERRIDE: Backend;
}

/// Connects to the database and stores the pool process-wide (same
/// `OnceLock` pattern as `larust-http`'s route-name registry). Call once
/// at startup, after config/`.env` has been loaded.
///
/// Builds an `sqlx::any::AnyPool` (runtime-generic - dispatches to
/// whichever real driver `database_url`'s scheme selects) rather than a
/// concretely-typed `SqlitePool`/`MySqlPool`, so every other framework
/// crate and every `#[derive(Model)]` struct works unchanged regardless
/// of which backend a given app actually runs against - see
/// `docs/ARCHITECTURE.md`'s database-backends section.
///
/// `AnyConnectOptions` is deliberately opaque (just a parsed `Url` -
/// confirmed by reading `sqlx-core`'s own source, it exposes no builder
/// methods for engine-specific settings like SQLite's WAL mode), so the
/// SQLite-only tuning this crate has always applied (WAL journal mode,
/// a 5s busy timeout so brief lock contention waits instead of failing
/// immediately, foreign keys on) can't be set through it directly.
/// `PoolOptions::after_connect` - generic over any backend, called once
/// per new physical connection - is the portable way to apply it: a
/// plain `PRAGMA` statement, only ever run when [`backend`] is actually
/// `Sqlite` (running a SQLite `PRAGMA` against a MySQL connection would
/// error). `create_if_missing(true)`'s equivalent is SQLite's own
/// `?mode=rwc` URL query parameter (confirmed against
/// `sqlx-sqlite`'s own URL parser) - appended automatically here so an
/// app's `.env` doesn't need to change to keep today's "just works on
/// first run" behavior.
///
/// `DB_SQLITE_READERS` sets the limit per read pool (1..=1024, default 5).
/// The SQLite writer always uses one connection.
/// `DB_SERVER_READERS` sets the server list pool limit (default 10).
/// A limit of zero routes lists through the regular server pool.
pub async fn connect(database_url: &str) -> Result<(), AppError> {
    sqlx::any::install_default_drivers();

    let backend = parse_backend(database_url)?;
    let group_commit = group_commit_mode(backend)?;
    let max_readers = if backend == Backend::Sqlite {
        let value = std::env::var_os("DB_SQLITE_READERS");
        Some(reader_limit(
            value.as_ref().map(|v| v.to_str().unwrap_or_default()),
        )?)
    } else {
        None
    };
    #[cfg(any(feature = "mysql", feature = "postgres"))]
    let server_readers = if backend == Backend::Sqlite {
        0
    } else {
        let value = std::env::var_os("DB_SERVER_READERS");
        server_reader_limit(value.as_ref().map(|v| v.to_str().unwrap_or_default()))?
    };
    BACKEND.set(backend).ok();

    // `sqlx::any::AnyConnectOptions::from_str` parses `database_url` with
    // the `url` crate's strict RFC 3986 parser (confirmed by reading
    // `sqlx-core`'s source) - unlike the old, SQLite-specific
    // `SqliteConnectOptions::from_str` this crate used before adding
    // MySQL support, which treated everything after `sqlite://` as a raw
    // filesystem path via plain string splitting and never went through a
    // URL parser at all. A Windows *absolute* path handed to `.display()`
    // (backslash separators, a `C:` drive letter right after `sqlite://`)
    // parses under RFC 3986 without erroring, but wrongly - `//` starts an
    // "authority" component, so `C:` gets read as `host:port`-shaped
    // (confirmed empirically: without this fix, the resulting connection
    // fails with SQLite's own "unable to open database file", meaning the
    // driver received a mangled path). Rewriting to `sqlite:///C:/...`
    // (three slashes: an explicitly *empty* authority followed by an
    // absolute path starting with `/`) sidesteps the ambiguity entirely -
    // the standard way any URL scheme represents "no host, absolute path"
    // (`file:///...` follows the identical convention). A *relative*
    // SQLite path (the common case - `sqlite://database/database.sqlite`,
    // this codebase's own scaffold default) is left alone beyond backslash
    // normalization: forcing a leading `/` onto it would silently turn it
    // into an absolute path rooted at the filesystem root, a real
    // behavioral change, not a parsing fix. This regression would
    // otherwise hit every framework crate's own `sqlite://{tempdir}/
    // test.sqlite`-shaped test helper (`larust-testing`, `larust-queue`,
    // `larust-permissions`, ...) on every Windows dev machine, since
    // `tempfile::tempdir()` always returns this exact absolute-path shape.
    let normalized;
    let database_url = match backend {
        Backend::Sqlite => {
            normalized = normalize_sqlite_url(database_url);
            normalized.as_str()
        }
        Backend::MySql | Backend::Postgres => database_url,
    };

    let connect_url = match backend {
        Backend::Sqlite => append_sqlite_url_param(database_url, "mode=rwc"),
        Backend::MySql | Backend::Postgres => database_url.to_string(),
    };
    let options =
        AnyConnectOptions::from_str(&connect_url).map_err(|e| AppError::Config(Box::new(e)))?;

    // SQLite gets exactly one connection; MySQL/Postgres get a real pool.
    // SQLite has exactly one writer lock for the whole database file,
    // period - WAL mode (below) lets readers avoid blocking on a writer
    // and vice versa, but it never lets two writers proceed at once, no
    // matter how many separate connections a pool hands out. A 10-
    // connection pool against SQLite doesn't buy any write concurrency;
    // it just means up to 10 connections can simultaneously discover the
    // lock is held and enter SQLite's own `busy_timeout` retry loop at
    // once - a real, reproduced production failure mode: a session-write-
    // heavy app saw `sqlx::query`'s own "slow statement" warnings climb
    // into the 5-17s range and then hard `(code: 5) database is locked`
    // errors once write volume was high enough, which a single, always-
    // uncontended connection (queued fairly through sqlx's own async
    // `PoolConnection` acquire instead of SQLite's blocking busy-handler)
    // doesn't hit at all - there's nothing else to contend with. This is a
    // well-established sqlx+SQLite pattern, not a Larust-specific
    // workaround. `busy_timeout` stays set regardless (see below) - it's
    // still real protection against a genuinely separate process (e.g. a
    // zero-downtime restart handoff's outgoing and incoming processes
    // both briefly holding a connection to the same file) contending for
    // the lock, which one connection *within* this process can't prevent.
    let max_connections = match backend {
        Backend::Sqlite => 1,
        Backend::MySql | Backend::Postgres => 10,
    };

    let pool_options = AnyPoolOptions::new()
        .min_connections(1)
        .max_connections(max_connections);
    let pool_options = match backend {
        Backend::Sqlite => pool_options,
        // Keep checks for idle network connections without adding a
        // server round trip to every checkout of a busy connection.
        Backend::MySql | Backend::Postgres => pool_options
            .test_before_acquire(false)
            .before_acquire(|conn, metadata| {
                Box::pin(check_server_connection(conn, metadata.idle_for))
            }),
    };
    let pool = pool_options
        .after_connect(move |conn, _meta| {
            Box::pin(async move {
                // `conn.execute(&str)` (the `Executor` trait method,
                // called directly on the connection - matching the exact
                // pattern sqlx's own `tests/any/pool.rs` uses in an
                // `after_connect` closure) accepts multiple `;`-separated
                // statements in one call, unlike `sqlx::query(...)`, which
                // only ever prepares one.
                use sqlx::Executor;
                match backend {
                    Backend::Sqlite => {
                        conn.execute(
                            "PRAGMA journal_mode = WAL; \
                             PRAGMA busy_timeout = 5000; \
                             PRAGMA foreign_keys = ON;",
                        )
                        .await?;
                    }
                    Backend::MySql => {
                        // Every identifier throughout this codebase - the
                        // query builder, `#[derive(Model)]`'s generated
                        // SQL, every ecosystem crate's own queries - is
                        // double-quoted (`"table"`, `"column"`), the
                        // ANSI-SQL/SQLite convention. MySQL's *default*
                        // `sql_mode` instead treats a double-quoted token
                        // as a string literal, not an identifier - so
                        // without this, every one of those queries would
                        // fail outright against a stock MySQL server.
                        // `ANSI_QUOTES` makes MySQL accept the same
                        // double-quote convention SQLite already uses,
                        // avoiding a rewrite of every quoted identifier in
                        // the framework. Appended via `CONCAT` (not a bare
                        // `SET sql_mode = 'ANSI_QUOTES'`) so it adds to
                        // the session's existing modes rather than
                        // silently dropping MySQL's own sane defaults
                        // (`STRICT_TRANS_TABLES`, etc.).
                        conn.execute(MYSQL_ANSI_QUOTES).await?;
                    }
                    Backend::Postgres => {
                        // No session pragma needed - double-quoted
                        // identifiers (`"table"`, `"column"`) are
                        // Postgres's own native standard-SQL convention,
                        // unlike MySQL's non-standard default `sql_mode`
                        // above. Every query this framework emits already
                        // quotes identifiers that way, so Postgres accepts
                        // them with zero configuration.
                    }
                }
                Ok(())
            })
        })
        .connect_with(options)
        .await
        .map_err(|e| AppError::Internal(Box::new(e)))?;

    #[cfg(feature = "mysql")]
    let mysql_reader = if backend == Backend::MySql && server_readers != 0 {
        let options = sqlx::mysql::MySqlConnectOptions::from_str(&connect_url)
            .map_err(|e| AppError::Config(Box::new(e)))?;
        Some(
            sqlx::mysql::MySqlPoolOptions::new()
                .max_connections(server_readers)
                .test_before_acquire(false)
                .before_acquire(|conn, metadata| {
                    Box::pin(check_server_connection(conn, metadata.idle_for))
                })
                .after_connect(|conn, _| {
                    Box::pin(async move {
                        sqlx::Executor::execute(conn, MYSQL_ANSI_QUOTES).await?;
                        Ok(())
                    })
                })
                .connect_lazy_with(options),
        )
    } else {
        None
    };
    #[cfg(feature = "postgres")]
    let postgres_reader = if backend == Backend::Postgres && server_readers != 0 {
        let options = sqlx::postgres::PgConnectOptions::from_str(&connect_url)
            .map_err(|e| AppError::Config(Box::new(e)))?;
        Some(
            sqlx::postgres::PgPoolOptions::new()
                .max_connections(server_readers)
                .test_before_acquire(false)
                .before_acquire(|conn, metadata| {
                    Box::pin(check_server_connection(conn, metadata.idle_for))
                })
                .connect_lazy_with(options),
        )
    } else {
        None
    };

    // Built only for SQLite, and only *after* the writer pool's own
    // `connect_with` above has resolved - WAL mode is a property of the
    // database file, set by whichever connection first opens it in
    // WAL-capable mode (the writer, via its own `after_connect` PRAGMA
    // above). sqlx's non-lazy `connect_with` doesn't return until at
    // least `min_connections` is established, so there's no race here:
    // the two `connect_with` calls are strictly sequenced by `.await` in
    // this one function. MySQL/Postgres skip this entirely - their
    // existing multi-connection pool already gives real concurrent
    // reads+writes via row-level locking, so a second pool would buy
    // nothing; `read_pool()` just returns the same pool `pool()` does for
    // those backends.
    #[cfg(feature = "sqlite")]
    let mut native_reader = None;
    #[cfg(feature = "sqlite")]
    let mut worker_options = None;
    let read_pool = if let Some(readers) = max_readers {
        let read_only_url = append_sqlite_url_param(database_url, "mode=ro");
        let read_only_options = AnyConnectOptions::from_str(&read_only_url)
            .map_err(|e| AppError::Config(Box::new(e)))?;
        #[cfg(feature = "sqlite")]
        {
            let options = sqlx::sqlite::SqliteConnectOptions::from_str(&read_only_url)
                .map_err(|e| AppError::Config(Box::new(e)))?
                .busy_timeout(std::time::Duration::from_secs(5));
            // Ask the active writer which file SQLite actually opened. This
            // also handles Windows drive paths and URL decoding consistently.
            // Leave connection-specific URL settings with SQLx.
            if !database_url.contains('?') && !database_url.contains(":memory:") {
                if let Ok(path) = sqlx::query_scalar::<_, String>(
                    "SELECT file FROM pragma_database_list WHERE name = 'main'",
                )
                .fetch_one(&pool)
                .await
                {
                    if !path.is_empty() {
                        worker_options = Some(SqliteWorkerOptions {
                            path: path.into(),
                            readers: (readers as usize).min(32),
                            pool: tokio::sync::OnceCell::new(),
                        });
                    }
                }
            }
            native_reader = Some(
                sqlx::sqlite::SqlitePoolOptions::new()
                    .max_connections(readers)
                    .connect_lazy_with(options),
            );
        }
        Some(
            AnyPoolOptions::new()
                .min_connections(1)
                .max_connections(readers)
                .after_connect(|conn, _meta| {
                    Box::pin(async move {
                        use sqlx::Executor;
                        // Only `busy_timeout` - `journal_mode`/
                        // `foreign_keys` either can't meaningfully apply
                        // to a read-only connection or are irrelevant to
                        // pure reads.
                        conn.execute("PRAGMA busy_timeout = 5000;").await?;
                        Ok(())
                    })
                })
                .connect_with(read_only_options)
                .await
                .map_err(|e| AppError::Internal(Box::new(e)))?,
        )
    } else {
        None
    };

    // Both pools are built before either `OnceLock` is set, so `connect()`
    // stays atomic: if building the reader pool had failed above, this
    // function would have already returned `Err` with `POOL` untouched,
    // letting a caller retry cleanly instead of hitting "connect() called
    // more than once" with only the writer half set up.
    POOL.set(pool).map_err(|_| {
        AppError::Internal(Box::new(std::io::Error::other(
            "connect() called more than once",
        )))
    })?;
    #[cfg(feature = "mysql")]
    if let Some(pool) = mysql_reader {
        MYSQL_READ_POOL
            .set(crate::server_reads::ReadPool::new(pool))
            .ok();
    }
    #[cfg(feature = "postgres")]
    if let Some(pool) = postgres_reader {
        POSTGRES_READ_POOL
            .set(crate::server_reads::ReadPool::new(pool))
            .ok();
    }
    #[cfg(feature = "sqlite")]
    if let Some(native_reader) = native_reader {
        SQLITE_FAST_POOL.set(native_reader).ok();
    }
    #[cfg(feature = "sqlite")]
    if let Some(worker_options) = worker_options {
        SQLITE_WORKERS.set(worker_options).ok();
    }
    if let Some(read_pool) = read_pool {
        // `POOL.set` above already guards against `connect()` running
        // twice - this can't fail in practice, `.ok()` just avoids a
        // second, redundant error path for the same impossible case.
        READ_POOL.set(read_pool).ok();
    }
    if !matches!(group_commit, GroupCommit::Disabled) {
        let pool = POOL.get().expect("writer pool was just set");
        GROUP_WRITER
            .set(crate::group_commit::GroupWriter::start(
                pool.clone(),
                backend,
                matches!(group_commit, GroupCommit::Adaptive),
            ))
            .ok();
    }

    Ok(())
}

/// This app's database backend - see [`Backend`]. Checks the task-local
/// override first (set only inside `with_pool_override`, alongside
/// `POOL_OVERRIDE`), then falls back to the process-wide [`BACKEND`] -
/// the identical two-step [`pool`] itself already uses for `POOL`/
/// `POOL_OVERRIDE`, kept consistent for the same reason: code that
/// branches on `backend()` to decide which dialect of SQL to emit must
/// agree with whichever pool `pool()` actually resolves to in the same
/// task, not whatever backend happened to connect first in the process.
/// Panics if neither is set, matching `larust_core::config()`'s own "real
/// caller-contract violation" reasoning (nothing before `connect()`/
/// `with_pool_override` could plausibly need to know the backend either).
pub fn backend() -> Backend {
    if let Ok(overridden) = BACKEND_OVERRIDE.try_with(|backend| *backend) {
        return overridden;
    }

    *BACKEND
        .get()
        .expect("larust_orm::backend() called before connect()")
}

/// Sets [`BACKEND`] from `database_url`'s scheme, without touching the
/// process-wide [`POOL`] - unlike [`connect`], safe to call more than
/// once per process (every call after the first is a harmless no-op, the
/// same `.ok()`-swallowed idempotency [`connect`] itself already gives
/// `BACKEND`). For `larust_testing::test_transaction`'s own
/// `connect_isolated`, which deliberately builds its own dedicated pool
/// *outside* the process-wide singleton (see that function's own doc
/// comment for why) but still needs `backend()` to resolve correctly for
/// whatever it runs - every framework crate's own bootstrap SQL branches
/// on it.
pub fn ensure_backend(database_url: &str) -> Result<Backend, AppError> {
    let backend = parse_backend(database_url)?;
    BACKEND.set(backend).ok();
    Ok(backend)
}

/// Rewrites a `sqlite:` URL so `sqlx::any::AnyConnectOptions::from_str`'s
/// strict RFC 3986 parsing (via the `url` crate) resolves it the same way
/// the old, lenient, SQLite-specific `SqliteConnectOptions::from_str` this
/// crate used before adding MySQL support always did - see [`connect`]'s
/// own doc comment for the full explanation of *why* this is needed at
/// all (in short: a Windows absolute path's `C:` drive letter, sitting
/// right after `sqlite://`, gets misread as a `host:port`-shaped URL
/// authority component otherwise).
///
/// Two independent fixes, both SQLite-only:
/// - Backslash path separators become forward slashes (accepted by every
///   SQLite/Windows filesystem API too, and never ambiguous with anything
///   URL syntax uses).
/// - A path that looks like a Windows drive-absolute path (`C:/...`) gets
///   an explicit empty authority inserted (`sqlite:///C:/...`, three
///   slashes) - the standard "no host, absolute path" URL convention
///   (`file:///...` follows the identical shape). A *relative* path
///   (`sqlite://database/database.sqlite`, this codebase's own scaffold
///   default) is deliberately left as a two-slash URL: forcing a leading
///   `/` onto it would silently turn it into a path rooted at the
///   filesystem root, a real behavior change, not a parsing fix.
pub fn normalize_sqlite_url(database_url: &str) -> String {
    let forward_slashes = database_url.replace('\\', "/");
    let path = forward_slashes
        .strip_prefix("sqlite://")
        .unwrap_or(&forward_slashes);
    let is_windows_drive_absolute = path.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && path.as_bytes().get(1) == Some(&b':');
    if is_windows_drive_absolute {
        format!("sqlite:///{path}")
    } else {
        forward_slashes
    }
}

/// Appends `param` (e.g. `"mode=rwc"`, `"mode=ro"`) to a SQLite connect
/// URL that's already past [`normalize_sqlite_url`] - joins with `?` if
/// this is the URL's first query parameter, `&` if it already has one.
/// Shared by [`connect`]'s writer-pool URL (`mode=rwc`) and [`read_pool`]'s
/// reader-pool URL (`mode=ro`).
fn append_sqlite_url_param(database_url: &str, param: &str) -> String {
    if database_url.contains('?') {
        format!("{database_url}&{param}")
    } else {
        format!("{database_url}?{param}")
    }
}

/// One placeholder for `backend` at 1-based position `n` in left-to-right
/// order across a statement - `"?"` for SQLite/MySQL, `"$n"` for Postgres
/// (confirmed by reading `sqlx-core`'s own doc comment: `sqlx::Any` does
/// **not** rewrite placeholders between dialects, so every framework crate
/// with a fixed, statically-known placeholder count in a hand-written SQL
/// string uses this instead of a bare `"?"` literal - `larust-cache`,
/// `larust-queue`, `larust-sanctum`, `larust-permissions`,
/// `larust-notifications`, `larust-http::session`, and this crate's own
/// `migrate.rs` all do. `QueryBuilder`'s own placeholder rendering
/// (`query_builder.rs`) has a genuinely *dynamic* count instead - a running
/// counter threaded through its own condition renderer - and doesn't use
/// this helper, but follows the identical `?`/`$n` split.
pub fn placeholder(backend: Backend, n: usize) -> String {
    match backend {
        Backend::Sqlite | Backend::MySql => "?".to_string(),
        Backend::Postgres => format!("${n}"),
    }
}

fn parse_backend(database_url: &str) -> Result<Backend, AppError> {
    if database_url.starts_with("sqlite:") {
        Ok(Backend::Sqlite)
    } else if database_url.starts_with("mysql:") {
        Ok(Backend::MySql)
    } else if database_url.starts_with("postgres:") || database_url.starts_with("postgresql:") {
        Ok(Backend::Postgres)
    } else {
        Err(AppError::Config(Box::new(std::io::Error::other(format!(
            "unsupported DATABASE_URL scheme in {database_url:?} - expected \
             \"sqlite:\", \"mysql:\", \"postgres:\", or \"postgresql:\""
        )))))
    }
}

/// Returns the pool every `#[derive(Model)]` method and `QueryBuilder`
/// call resolves its connection through - this single resolution point
/// (not a parameter threaded through every generated method) is what
/// makes `with_pool_override` below work at all. Checks the task-local
/// override first (set only inside `larust_testing::test_transaction`),
/// then falls back to the process-wide pool. Errors (rather than panics)
/// if neither is set - a misconfigured startup order is a real
/// possibility (e.g. a route handler running before `main` finishes
/// wiring up the database), not a truly unreachable state.
pub fn pool() -> Result<&'static AnyPool, AppError> {
    if let Ok(overridden) = POOL_OVERRIDE.try_with(|pool| *pool) {
        return Ok(overridden);
    }

    POOL.get().ok_or_else(|| {
        AppError::Internal(Box::new(std::io::Error::other(
            "database not connected; call larust_orm::connect() \
             (via larust_support::orm::connect) at startup before serving requests",
        )))
    })
}

/// The generic pool for fallback and explicit read queries.
/// Eligible SQLite lists and counts use dedicated workers.
/// For SQLite this is a dedicated, engine-enforced read-only
/// connection pool (`?mode=ro`, see [`connect`]'s own doc comment) that
/// lets reads proceed concurrently with each other and with the single
/// writer connection, instead of serializing behind it the way they do
/// through [`pool`] alone.
///
/// Checks `POOL_OVERRIDE` first, identically to [`pool`] - this is what
/// keeps `larust_testing::test_transaction`'s isolated-pool override and
/// `test_db()` working with no test-infra changes at all. Falls back to
/// [`pool`] itself when no dedicated reader pool exists: MySQL/Postgres
/// (their own multi-connection pool already handles concurrent reads and
/// writes via row-level locking, so no second pool is ever built for
/// them), or SQLite before [`connect`] has run (giving the same
/// "not connected yet" error `pool()` would give in that case).
///
/// Don't hold a transaction open against this pool - a long-held read
/// snapshot delays SQLite's own WAL checkpoint for every other reader and
/// writer sharing the file.
pub fn read_pool() -> Result<&'static AnyPool, AppError> {
    if let Ok(overridden) = POOL_OVERRIDE.try_with(|pool| *pool) {
        return Ok(overridden);
    }

    match READ_POOL.get() {
        Some(read_pool) => Ok(read_pool),
        None => pool(),
    }
}

/// Runs `fut` with `pool` (and `backend`, its own [`backend`] override -
/// always scoped together, never independently, so [`pool`] and
/// [`backend`] can never disagree about which database `fut` is actually
/// talking to) resolved by every `pool()`/`backend()` call made from
/// within it - and from anything it directly `.await`s, since a
/// `tokio::task_local!` is visible throughout one task's execution. A
/// future `fut` hands off to `tokio::spawn` as a *separate* detached
/// task would **not** see this override (spawned tasks don't inherit
/// their parent's task-locals) - confirmed nothing in `larust-orm`'s or
/// `larust-macros`' generated code does that (`grep` for `tokio::spawn`/
/// `join_all` in both turns up nothing), so this is safe for every
/// existing `#[derive(Model)]`/`QueryBuilder` call path today.
///
/// Used by `larust_testing::test_transaction`; not meant for application
/// code - there is deliberately no equivalent re-exported through
/// `larust_support::orm`.
pub async fn with_pool_override<F: Future>(
    pool: &'static AnyPool,
    backend: Backend,
    fut: F,
) -> F::Output {
    POOL_OVERRIDE
        .scope(pool, BACKEND_OVERRIDE.scope(backend, fut))
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqlite_reader_limits() {
        assert_eq!(reader_limit(None).unwrap(), 5);
        assert_eq!(reader_limit(Some("2")).unwrap(), 2);
        for value in ["", "0", "1.1", "-1", "1025", "invalid"] {
            assert!(reader_limit(Some(value)).is_err());
        }
    }

    #[cfg(any(feature = "mysql", feature = "postgres"))]
    #[test]
    fn server_reader_limits() {
        assert_eq!(server_reader_limit(None).unwrap(), 10);
        assert_eq!(server_reader_limit(Some("0")).unwrap(), 0);
        assert_eq!(server_reader_limit(Some("4")).unwrap(), 4);
        assert_eq!(server_reader_limit(Some("1024")).unwrap(), 1024);
        for value in ["", "1.1", "-1", "1025", "invalid"] {
            assert!(server_reader_limit(Some(value)).is_err());
        }
    }

    #[test]
    fn parse_backend_recognizes_sqlite() {
        assert_eq!(
            parse_backend("sqlite://database/database.sqlite").unwrap(),
            Backend::Sqlite
        );
    }

    #[test]
    fn parse_backend_recognizes_mysql() {
        assert_eq!(
            parse_backend("mysql://root@127.0.0.1/app").unwrap(),
            Backend::MySql
        );
    }

    #[test]
    fn parse_backend_recognizes_postgres() {
        assert_eq!(
            parse_backend("postgres://root@127.0.0.1/app").unwrap(),
            Backend::Postgres
        );
        assert_eq!(
            parse_backend("postgresql://root@127.0.0.1/app").unwrap(),
            Backend::Postgres
        );
    }

    #[test]
    fn normalize_sqlite_url_leaves_a_relative_path_alone() {
        assert_eq!(
            normalize_sqlite_url("sqlite://database/database.sqlite"),
            "sqlite://database/database.sqlite"
        );
    }

    #[test]
    fn normalize_sqlite_url_converts_backslashes_in_a_windows_absolute_path() {
        assert_eq!(
            normalize_sqlite_url(r"sqlite://C:\Users\me\AppData\Local\Temp\abc\test.sqlite"),
            "sqlite:///C:/Users/me/AppData/Local/Temp/abc/test.sqlite"
        );
    }

    #[test]
    fn normalize_sqlite_url_adds_the_third_slash_for_a_drive_absolute_path_already_using_forward_slashes(
    ) {
        assert_eq!(
            normalize_sqlite_url("sqlite://C:/Users/me/test.sqlite"),
            "sqlite:///C:/Users/me/test.sqlite"
        );
    }

    #[test]
    fn normalize_sqlite_url_leaves_a_unix_style_absolute_path_alone() {
        assert_eq!(
            normalize_sqlite_url("sqlite:///var/lib/app/database.sqlite"),
            "sqlite:///var/lib/app/database.sqlite"
        );
    }

    #[test]
    fn parse_backend_rejects_an_unsupported_scheme() {
        assert!(parse_backend("mongodb://localhost/app").is_err());
    }

    #[test]
    fn append_sqlite_url_param_adds_the_first_query_param_with_a_question_mark() {
        assert_eq!(
            append_sqlite_url_param("sqlite://database/database.sqlite", "mode=rwc"),
            "sqlite://database/database.sqlite?mode=rwc"
        );
    }

    #[test]
    fn append_sqlite_url_param_adds_a_second_query_param_with_an_ampersand() {
        assert_eq!(
            append_sqlite_url_param("sqlite://database/database.sqlite?cache=shared", "mode=ro"),
            "sqlite://database/database.sqlite?cache=shared&mode=ro"
        );
    }
}
