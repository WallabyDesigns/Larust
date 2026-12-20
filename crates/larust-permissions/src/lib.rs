//! Roles and permissions - Laravel's `spatie/laravel-permission`, the
//! single most commonly-installed third-party Laravel package (see
//! `crates/larust-convert/src/composer.rs`'s `TIER_1` table, which points
//! here for it), narrowed to its core role/permission-assignment shape.
//!
//! **A hybrid design, not a straight port** - worth explaining up front,
//! since it deliberately bends a rule this codebase otherwise holds hard.
//! `larust_auth::Policy`'s own doc comment states the house style plainly:
//! "a typo in an ability name is a compile error, not a silently-always-
//! false runtime lookup." Spatie's package is the opposite by *design* -
//! an admin edits roles and permissions from a settings screen, with no
//! redeploy, which is the entire point of the package existing instead of
//! everyone just writing `Policy` methods. That's genuinely runtime data,
//! not a corner this crate is cutting.
//!
//! So the split is: **names are compile-checked, assignment is not.** An
//! app defines its own permission/role set as a plain Rust type
//! implementing [`PermissionName`]/[`RoleName`] - a typo in
//! `Permission::EditPosts` is caught by `rustc`, same as any other
//! misspelled identifier. What *is* runtime data, stored in SQLite, is
//! purely the assignment graph: which roles exist, which permissions each
//! role carries, and which users have which roles/permissions - exactly
//! the part an admin actually needs to change without a redeploy.
//!
//! Re-exported through `larust_support::permission` (see
//! `crates/larust-support/src/lib.rs`) so generated apps depend only on
//! `larust-support`, never on this crate directly.
//!
//! **`@can(expr)`/`@role(expr)` template directives now exist** (see
//! `larust_view::ast::Node::Can`/`Node::Role`, and their codegen in
//! `larust-macros/src/view.rs`) - a `.blade.xr` template checks
//! `has_permission_to`/`has_role` directly, without a route handler
//! pre-computing a bool and passing it in as a plain context variable.
//! `expr` is a raw Rust expression (`@can(Permission::EditPosts)`, not a
//! quoted string), carrying this crate's own "names are compile-checked"
//! half of its hybrid design all the way into templates - a typo'd
//! variant name is a `rustc` error at the template's own call site, the
//! same guarantee this crate's Rust-side callers already have. Requires a
//! `user: &U` (`U: Authenticatable`) binding in the `view!` context and an
//! async, `Result`-returning call site, checked eagerly at macro-expansion
//! time - the same shape `@wire(...)`'s own `session` requirement already
//! established.
//!
//! **[`AdminRole`]/[`is_admin`]/[`authorize_admin`]** are Laravel's
//! `$user->isAdmin()` - a compile-checked marker trait naming which of an
//! app's own [`RoleName`] variants is the "admin" one, rather than a
//! hardcoded `"admin"` string that would silently never match an app
//! whose top role happens to be spelled differently (this repo's own
//! `demo` app calls its top role `Role::Moderator`).
//!
//! ## Deliberately out of scope for this version
//!
//! - **No `role:admin`/`permission:edit-posts` middleware-string
//!   recognition** in `xr convert`. `crates/larust-convert/src/routes.rs`
//!   already blanket-defers every `Route::middleware(...)->group(...)`
//!   call, deliberately (its own doc comment: "exactly the kind of
//!   semantic judgment call this phase avoids") - this crate doesn't
//!   special-case spatie's own aliases within that existing boundary.

use larust_auth::{authorize, Authenticatable};
use larust_core::AppError;
use larust_orm::Backend;
use sqlx::AnyPool;
use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

/// A caller-defined permission name - implemented on an app's own enum
/// (or unit structs), the same "typo is a compile error" precedent
/// `larust_auth::Policy`/`larust_queue::Job::JOB_TYPE`/
/// `larust_notifications::Notification::NOTIFICATION_TYPE` already set. A
/// method, not an associated const, because an app's permission set is
/// naturally one enum with many variants, and Rust has no per-variant
/// associated consts:
///
/// ```ignore
/// #[derive(Copy, Clone)]
/// enum Permission { EditPosts, DeleteUsers }
/// impl larust_support::permission::PermissionName for Permission {
///     fn name(&self) -> &'static str {
///         match self {
///             Permission::EditPosts => "edit-posts",
///             Permission::DeleteUsers => "delete-users",
///         }
///     }
/// }
/// ```
pub trait PermissionName: Copy + Send + Sync + 'static {
    fn name(&self) -> &'static str;
}

/// A caller-defined role name - see [`PermissionName`]'s own doc comment,
/// same shape and same reasoning.
pub trait RoleName: Copy + Send + Sync + 'static {
    fn name(&self) -> &'static str;
}

/// Names which of an app's own [`RoleName`] variants is its "admin" one -
/// Laravel's own `$user->isAdmin()` is usually a hand-rolled method apps
/// write for themselves (there's no such method on Laravel's base `User`);
/// this is the compile-checked equivalent, one implementation per app
/// instead of one per project reinventing the same `hasRole('admin')`
/// one-liner. Deliberately a trait, not a hardcoded `"admin"` string
/// literal baked into [`is_admin`] itself - this crate has no way to know
/// an app's own role variant is actually *named* `Admin` (the demo app's
/// own top-level role, for instance, is `Role::Moderator`), and a magic
/// string would be exactly the "silently-always-false on a typo" failure
/// mode this crate's own module doc comment says it avoids everywhere
/// else. One method, returning the app's own designated variant:
///
/// ```ignore
/// impl larust_support::permission::AdminRole for Role {
///     fn admin() -> Self { Role::Admin }
/// }
/// ```
pub trait AdminRole: RoleName {
    fn admin() -> Self;
}

/// Where the role/permission graph is stored.
///
/// [`Storage::Larust`] (the default) is this crate's own five tables,
/// created on first use. [`Storage::Spatie`] reads and writes the tables a
/// converted Laravel app's database already has from
/// `spatie/laravel-permission` (`roles`/`permissions` with `guard_name`,
/// `model_has_roles`, `model_has_permissions`, `role_has_permissions`), so
/// a port shares the live role assignments with the Laravel app instead of
/// copying them into tables that drift. In that mode nothing is ever
/// created: the tables are the Laravel app's, managed by its migrations.
///
/// Spatie's optional teams column is not supported.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Storage {
    /// This crate's own tables (`roles`, `permissions`, `role_permissions`,
    /// `user_roles`, `user_permissions`), created on first use.
    Larust,
    /// `spatie/laravel-permission`'s existing tables; never created here.
    Spatie {
        /// The morph type stored for users, e.g. `App\Models\User`
        /// (or the morph-map alias the Laravel app registered).
        model_type: &'static str,
        /// The auth guard the roles and permissions belong to (`web`).
        guard: &'static str,
    },
}

static STORAGE: Mutex<Storage> = Mutex::new(Storage::Larust);

/// Selects where roles and permissions are stored - call once at boot,
/// before the first check. See [`Storage`].
pub fn use_storage(storage: Storage) {
    *STORAGE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = storage;
}

fn storage() -> Storage {
    *STORAGE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The tables and columns of the current [`Storage`].
struct Layout {
    user_roles: &'static str,
    user_permissions: &'static str,
    role_permissions: &'static str,
    /// The user-id column of `user_roles`/`user_permissions`.
    user_column: &'static str,
    /// Spatie's `model_type`, filtered on and written with every user row.
    model_type: Option<&'static str>,
    /// Spatie's `guard_name`, filtered on and written with every role and
    /// permission row.
    guard: Option<&'static str>,
}

fn layout() -> Layout {
    match storage() {
        Storage::Larust => Layout {
            user_roles: "user_roles",
            user_permissions: "user_permissions",
            role_permissions: "role_permissions",
            user_column: "user_id",
            model_type: None,
            guard: None,
        },
        Storage::Spatie { model_type, guard } => Layout {
            user_roles: "model_has_roles",
            user_permissions: "model_has_permissions",
            role_permissions: "role_has_permissions",
            user_column: "model_id",
            model_type: Some(model_type),
            guard: Some(guard),
        },
    }
}

/// Numbers placeholders in order (Postgres' `$N`), so optional filters can
/// be appended without hand-counting.
struct Placeholders {
    backend: Backend,
    next: usize,
}

impl Placeholders {
    fn new() -> Self {
        Self {
            backend: larust_orm::backend(),
            next: 0,
        }
    }

    fn next(&mut self) -> String {
        self.next += 1;
        larust_orm::placeholder(self.backend, self.next)
    }
}

/// Same lazy self-bootstrap idiom `larust-notifications`'s `ensure_table`
/// establishes - plain `CREATE TABLE IF NOT EXISTS` statements, no
/// migration file and no explicit startup call needed anywhere.
///
/// Memoized, but **not** behind a single process-wide flag - that was a
/// real regression once already (see `larust-notifications`'s own doc
/// comment): `larust_testing::test_transaction` swaps in a *different*
/// `&'static AnyPool` per test (a fresh, never-migrated-by-this-module
/// database), so one global "already ensured" bool would wrongly skip
/// table creation for a database that never actually got it. Keyed by
/// the pool's own memory address instead: production always resolves the
/// same process-wide pool (`larust_orm::pool()`'s own `OnceLock`), so
/// this ensures once for the life of the process; each test's own
/// swapped-in pool is a different address, so it gets its own cache entry
/// and is ensured fresh. Safe to key on the raw address rather than the
/// pool's identity via some other means: a pool is never deallocated
/// before process exit (the process-wide one lives in a `OnceLock` that's
/// never cleared; a test's own lives for that whole test), so no address
/// is ever reused by an unrelated pool while an entry for it is still
/// live in this cache. The short lock below is only ever held for a
/// `HashSet` lookup/insert, never across the `.await` calls that actually
/// touch the database, so concurrent callers first hitting a genuinely
/// new pool can't serialize behind each other here - at worst, more than
/// one of them redundantly runs the (idempotent, `IF NOT EXISTS`)
/// statements once before the cache entry lands, which is still strictly
/// better than every call paying that cost forever.
///
/// `user_id`/`role_id`/`permission_id` are plain `INTEGER`, not typed
/// foreign keys into an app-owned `users` table this crate has no
/// visibility into - the same reasoning `larust-notifications`'s own
/// `notifiable_id` column already uses. `user_permissions` (direct,
/// role-independent grants) covers spatie's own "direct permission" case,
/// for fidelity with the package this is standing in for.
async fn ensure_tables(pool: &AnyPool) -> Result<(), AppError> {
    // Spatie's tables belong to the Laravel app's own migrations.
    if storage() != Storage::Larust {
        return Ok(());
    }
    static ENSURED_POOLS: OnceLock<Mutex<HashSet<usize>>> = OnceLock::new();
    let key = pool as *const AnyPool as usize;
    let cache = ENSURED_POOLS.get_or_init(|| Mutex::new(HashSet::new()));
    if cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains(&key)
    {
        return Ok(());
    }

    let (roles_table, permissions_table) = match larust_orm::backend() {
        Backend::Sqlite => (
            "CREATE TABLE IF NOT EXISTS roles (\
                id INTEGER PRIMARY KEY AUTOINCREMENT, \
                name TEXT NOT NULL UNIQUE\
             )",
            "CREATE TABLE IF NOT EXISTS permissions (\
                id INTEGER PRIMARY KEY AUTOINCREMENT, \
                name TEXT NOT NULL UNIQUE\
             )",
        ),
        Backend::MySql => (
            "CREATE TABLE IF NOT EXISTS roles (\
                id INTEGER PRIMARY KEY AUTO_INCREMENT, \
                name VARCHAR(255) NOT NULL UNIQUE\
             )",
            "CREATE TABLE IF NOT EXISTS permissions (\
                id INTEGER PRIMARY KEY AUTO_INCREMENT, \
                name VARCHAR(255) NOT NULL UNIQUE\
             )",
        ),
        Backend::Postgres => (
            "CREATE TABLE IF NOT EXISTS roles (\
                id INTEGER GENERATED ALWAYS AS IDENTITY PRIMARY KEY, \
                name TEXT NOT NULL UNIQUE\
             )",
            "CREATE TABLE IF NOT EXISTS permissions (\
                id INTEGER GENERATED ALWAYS AS IDENTITY PRIMARY KEY, \
                name TEXT NOT NULL UNIQUE\
             )",
        ),
    };

    for statement in [
        roles_table,
        permissions_table,
        "CREATE TABLE IF NOT EXISTS role_permissions (\
            role_id INTEGER NOT NULL REFERENCES roles(id), \
            permission_id INTEGER NOT NULL REFERENCES permissions(id), \
            PRIMARY KEY (role_id, permission_id)\
         )",
        "CREATE TABLE IF NOT EXISTS user_roles (\
            user_id INTEGER NOT NULL, \
            role_id INTEGER NOT NULL REFERENCES roles(id), \
            PRIMARY KEY (user_id, role_id)\
         )",
        "CREATE TABLE IF NOT EXISTS user_permissions (\
            user_id INTEGER NOT NULL, \
            permission_id INTEGER NOT NULL REFERENCES permissions(id), \
            PRIMARY KEY (user_id, permission_id)\
         )",
    ] {
        sqlx::query(statement)
            .execute(pool)
            .await
            .map_err(|source| AppError::Internal(Box::new(source)))?;
    }

    cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(key);
    Ok(())
}

/// Three different ways to say "insert this row, and if it collides with
/// an existing unique/primary key, silently do nothing instead of
/// erroring": `INSERT OR IGNORE` (SQLite), `INSERT IGNORE` (MySQL), and
/// `INSERT ... ON CONFLICT DO NOTHING` (Postgres - no `INSERT OR IGNORE`
/// syntax at all, and the conflict clause goes at the *end*, not as a
/// prefix verb, unlike the other two). Every one of this crate's
/// idempotent-insert call sites builds its SQL through this one function.
/// `literals` are columns given SQL expressions rather than bound values
/// (Spatie's `created_at`/`updated_at`).
fn insert_ignore_sql(table: &str, columns: &[&str], literals: &[(&str, &str)]) -> String {
    let backend = larust_orm::backend();
    let mut placeholders = Placeholders::new();
    let column_list = columns
        .iter()
        .chain(literals.iter().map(|(column, _)| column))
        .copied()
        .collect::<Vec<_>>()
        .join(", ");
    let values = columns
        .iter()
        .map(|_| placeholders.next())
        .chain(
            literals
                .iter()
                .map(|(_, expression)| (*expression).to_string()),
        )
        .collect::<Vec<_>>()
        .join(", ");
    match backend {
        Backend::Sqlite => {
            format!("INSERT OR IGNORE INTO {table} ({column_list}) VALUES ({values})")
        }
        Backend::MySql => {
            format!("INSERT IGNORE INTO {table} ({column_list}) VALUES ({values})")
        }
        Backend::Postgres => {
            format!("INSERT INTO {table} ({column_list}) VALUES ({values}) ON CONFLICT DO NOTHING")
        }
    }
}

const TIMESTAMPS: [(&str, &str); 2] = [
    ("created_at", "CURRENT_TIMESTAMP"),
    ("updated_at", "CURRENT_TIMESTAMP"),
];

fn internal(source: sqlx::Error) -> AppError {
    AppError::Internal(Box::new(source))
}

/// `SELECT id FROM {table} WHERE name = ?` (and the guard, under Spatie).
async fn named_id(pool: &AnyPool, table: &str, name: &str) -> Result<Option<i64>, AppError> {
    let layout = layout();
    let mut placeholders = Placeholders::new();
    let mut sql = format!(
        "SELECT id FROM {table} WHERE name = {}",
        placeholders.next()
    );
    if layout.guard.is_some() {
        sql.push_str(&format!(" AND guard_name = {}", placeholders.next()));
    }
    let mut query = sqlx::query_as::<_, (i64,)>(sqlx::AssertSqlSafe(sql)).bind(name.to_string());
    if let Some(guard) = layout.guard {
        query = query.bind(guard);
    }
    let row = query.fetch_optional(pool).await.map_err(internal)?;
    Ok(row.map(|(id,)| id))
}

async fn role_id(pool: &AnyPool, role: &str) -> Result<Option<i64>, AppError> {
    named_id(pool, "roles", role).await
}

async fn permission_id(pool: &AnyPool, permission: &str) -> Result<Option<i64>, AppError> {
    named_id(pool, "permissions", permission).await
}

/// Inserts a named role/permission row if it doesn't exist yet.
async fn create_named(table: &str, name: &str) -> Result<(), AppError> {
    let pool = larust_orm::pool()?;
    ensure_tables(pool).await?;
    let layout = layout();
    let Some(guard) = layout.guard else {
        sqlx::query(sqlx::AssertSqlSafe(insert_ignore_sql(
            table,
            &["name"],
            &[],
        )))
        .bind(name.to_string())
        .execute(pool)
        .await
        .map_err(internal)?;
        return Ok(());
    };
    // Spatie's unique key is (name, guard_name), but checking first keeps
    // this idempotent on databases created without that index too. Without
    // the index, two concurrent first calls can still both insert (check
    // then insert is not atomic); with it, the insert-ignore covers that.
    if named_id(pool, table, name).await?.is_some() {
        return Ok(());
    }
    sqlx::query(sqlx::AssertSqlSafe(insert_ignore_sql(
        table,
        &["name", "guard_name"],
        &TIMESTAMPS,
    )))
    .bind(name.to_string())
    .bind(guard)
    .execute(pool)
    .await
    .map_err(internal)?;
    Ok(())
}

/// Links a user to a role/permission id in `user_roles`/`user_permissions`.
async fn link_user(
    pool: &AnyPool,
    table: &str,
    id_column: &str,
    user_id: i64,
    id: i64,
) -> Result<(), AppError> {
    let layout = layout();
    let mut columns = vec![layout.user_column, id_column];
    if layout.model_type.is_some() {
        columns.push("model_type");
    }
    let sql = insert_ignore_sql(table, &columns, &[]);
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(user_id).bind(id);
    if let Some(model_type) = layout.model_type {
        query = query.bind(model_type);
    }
    query.execute(pool).await.map_err(internal)?;
    Ok(())
}

/// Creates `role` if it doesn't already exist - idempotent (`INSERT OR
/// IGNORE`), matching the `Role::firstOrCreate`-style call a spatie-backed
/// app's own seeder would make. Typically called once, at app boot or
/// from a seeder, for every variant of the app's `RoleName` enum.
pub async fn create_role(role: impl RoleName) -> Result<(), AppError> {
    create_named("roles", role.name()).await
}

/// Creates `permission` if it doesn't already exist - see [`create_role`],
/// same idempotent shape.
pub async fn create_permission(permission: impl PermissionName) -> Result<(), AppError> {
    create_named("permissions", permission.name()).await
}

/// Grants `role` the ability to do `permission` - every user later
/// assigned `role` inherits it (see [`has_permission_to`]). `NotFound` if
/// either `role` or `permission` hasn't been [`create_role`]/
/// [`create_permission`]d yet - deliberately not auto-created from this
/// call, so a typo'd name here fails loudly instead of silently seeding a
/// stray row nothing else references.
pub async fn grant_role_permission(
    role: impl RoleName,
    permission: impl PermissionName,
) -> Result<(), AppError> {
    let pool = larust_orm::pool()?;
    ensure_tables(pool).await?;

    let Some(role_id) = role_id(pool, role.name()).await? else {
        return Err(AppError::NotFound);
    };
    let Some(permission_id) = permission_id(pool, permission.name()).await? else {
        return Err(AppError::NotFound);
    };

    sqlx::query(sqlx::AssertSqlSafe(insert_ignore_sql(
        layout().role_permissions,
        &["role_id", "permission_id"],
        &[],
    )))
    .bind(role_id)
    .bind(permission_id)
    .execute(pool)
    .await
    .map_err(internal)?;
    Ok(())
}

/// Assigns `role` to `user` - Laravel's `$user->assignRole('admin')`.
/// `NotFound` if `role` hasn't been [`create_role`]d yet, same reasoning
/// as [`grant_role_permission`].
pub async fn assign_role<U: Authenticatable>(
    user: &U,
    role: impl RoleName,
) -> Result<(), AppError> {
    let pool = larust_orm::pool()?;
    ensure_tables(pool).await?;

    let Some(role_id) = role_id(pool, role.name()).await? else {
        return Err(AppError::NotFound);
    };
    link_user(
        pool,
        layout().user_roles,
        "role_id",
        user.auth_id(),
        role_id,
    )
    .await
}

/// Removes `role` from `user`, if they had it - a legal no-op if they
/// didn't (same "no meaningful double-removal error" reasoning
/// `larust-notifications`'s `mark_as_read` already applies to marking an
/// already-read notification read again). A nonexistent *role name* is
/// still `NotFound`, distinct from "existing role, not currently assigned".
pub async fn remove_role<U: Authenticatable>(
    user: &U,
    role: impl RoleName,
) -> Result<(), AppError> {
    let pool = larust_orm::pool()?;
    ensure_tables(pool).await?;

    let Some(role_id) = role_id(pool, role.name()).await? else {
        return Err(AppError::NotFound);
    };

    let layout = layout();
    let mut placeholders = Placeholders::new();
    let mut delete_sql = format!(
        "DELETE FROM {} WHERE {} = {} AND role_id = {}",
        layout.user_roles,
        layout.user_column,
        placeholders.next(),
        placeholders.next(),
    );
    if layout.model_type.is_some() {
        delete_sql.push_str(&format!(" AND model_type = {}", placeholders.next()));
    }
    let mut query = sqlx::query(sqlx::AssertSqlSafe(delete_sql))
        .bind(user.auth_id())
        .bind(role_id);
    if let Some(model_type) = layout.model_type {
        query = query.bind(model_type);
    }
    query.execute(pool).await.map_err(internal)?;
    Ok(())
}

/// `true` if `user` currently has `role` assigned. An unrecognized role
/// name (never [`create_role`]d) simply reads as `false`, not an error -
/// unlike the write-side functions above, a read has no "which row did
/// you mean" ambiguity to fail loudly about.
pub async fn has_role<U: Authenticatable>(user: &U, role: impl RoleName) -> Result<bool, AppError> {
    let pool = larust_orm::pool()?;
    ensure_tables(pool).await?;

    let layout = layout();
    let mut placeholders = Placeholders::new();
    let (user_filter, binds) = user_filter(&layout, "ur", &mut placeholders, user.auth_id());
    let name = placeholders.next();
    let guard_filter = layout
        .guard
        .map(|_| format!(" AND r.guard_name = {}", placeholders.next()))
        .unwrap_or_default();
    // `(i64,)`, not `(bool,)`: `SELECT EXISTS(...)` returns a 0/1 integer
    // on both backends, and sqlx's `Any` driver - unlike the concrete
    // `Sqlite`/`MySql` types - doesn't coerce an integer column into
    // `bool` (confirmed empirically: decoding straight into `bool` here
    // fails with "Rust type `bool` is not compatible with SQL type
    // `BIGINT`" through `Any`), so the `!= 0` conversion is done by hand.
    let sql = format!(
        "SELECT EXISTS(\
            SELECT 1 FROM {} ur \
            JOIN roles r ON r.id = ur.role_id \
            WHERE {user_filter} AND r.name = {name}{guard_filter}\
         )",
        layout.user_roles,
    );
    let mut query = sqlx::query_as::<_, (i64,)>(sqlx::AssertSqlSafe(sql));
    query = binds.bind(query);
    query = query.bind(role.name());
    if let Some(guard) = layout.guard {
        query = query.bind(guard);
    }
    let (exists,) = query.fetch_one(pool).await.map_err(internal)?;
    Ok(exists != 0)
}

/// The values bound by [`user_filter`]'s clause, in order.
struct UserBinds {
    user_id: i64,
    model_type: Option<&'static str>,
}

impl UserBinds {
    fn bind<'q, O>(
        &self,
        query: sqlx::query::QueryAs<'q, sqlx::Any, O, sqlx::any::AnyArguments>,
    ) -> sqlx::query::QueryAs<'q, sqlx::Any, O, sqlx::any::AnyArguments> {
        let query = query.bind(self.user_id);
        match self.model_type {
            Some(model_type) => query.bind(model_type),
            None => query,
        }
    }
}

/// `{alias}.user_id = ?` - plus Spatie's `model_type`, so another model's
/// rows with the same id never count as the user's.
fn user_filter(
    layout: &Layout,
    alias: &str,
    placeholders: &mut Placeholders,
    user_id: i64,
) -> (String, UserBinds) {
    let mut clause = format!("{alias}.{} = {}", layout.user_column, placeholders.next());
    if layout.model_type.is_some() {
        clause.push_str(&format!(
            " AND {alias}.model_type = {}",
            placeholders.next()
        ));
    }
    (
        clause,
        UserBinds {
            user_id,
            model_type: layout.model_type,
        },
    )
}

/// Grants `permission` to `user` directly, bypassing roles entirely -
/// Laravel's `$user->givePermissionTo('edit-posts')`. `NotFound` if
/// `permission` hasn't been [`create_permission`]d yet.
pub async fn give_permission_to<U: Authenticatable>(
    user: &U,
    permission: impl PermissionName,
) -> Result<(), AppError> {
    let pool = larust_orm::pool()?;
    ensure_tables(pool).await?;

    let Some(permission_id) = permission_id(pool, permission.name()).await? else {
        return Err(AppError::NotFound);
    };
    link_user(
        pool,
        layout().user_permissions,
        "permission_id",
        user.auth_id(),
        permission_id,
    )
    .await
}

/// `true` if `user` has `permission` - granted directly via
/// [`give_permission_to`], *or* inherited through any role assigned via
/// [`assign_role`] that was in turn granted it via
/// [`grant_role_permission`]. One query, not two round trips. Same
/// "unrecognized name reads as `false`" reasoning as [`has_role`].
pub async fn has_permission_to<U: Authenticatable>(
    user: &U,
    permission: impl PermissionName,
) -> Result<bool, AppError> {
    let pool = larust_orm::pool()?;
    ensure_tables(pool).await?;

    let layout = layout();
    let mut placeholders = Placeholders::new();
    let (direct_user, direct_binds) = user_filter(&layout, "up", &mut placeholders, user.auth_id());
    let direct_name = placeholders.next();
    let direct_guard = layout
        .guard
        .map(|_| format!(" AND p.guard_name = {}", placeholders.next()))
        .unwrap_or_default();
    let (role_user, role_binds) = user_filter(&layout, "ur", &mut placeholders, user.auth_id());
    let role_name = placeholders.next();
    let role_guard = layout
        .guard
        .map(|_| format!(" AND p.guard_name = {}", placeholders.next()))
        .unwrap_or_default();
    // `(i64,)`, not `(bool,)` - see `has_role`'s own comment on why.
    let sql = format!(
        "SELECT EXISTS(\
            SELECT 1 FROM {user_permissions} up \
            JOIN permissions p ON p.id = up.permission_id \
            WHERE {direct_user} AND p.name = {direct_name}{direct_guard}\
         ) OR EXISTS(\
            SELECT 1 FROM {user_roles} ur \
            JOIN {role_permissions} rp ON rp.role_id = ur.role_id \
            JOIN permissions p ON p.id = rp.permission_id \
            WHERE {role_user} AND p.name = {role_name}{role_guard}\
         )",
        user_permissions = layout.user_permissions,
        user_roles = layout.user_roles,
        role_permissions = layout.role_permissions,
    );
    let mut query = direct_binds
        .bind(sqlx::query_as::<_, (i64,)>(sqlx::AssertSqlSafe(sql)))
        .bind(permission.name());
    if let Some(guard) = layout.guard {
        query = query.bind(guard);
    }
    query = role_binds.bind(query).bind(permission.name());
    if let Some(guard) = layout.guard {
        query = query.bind(guard);
    }
    let (exists,) = query.fetch_one(pool).await.map_err(internal)?;
    Ok(exists != 0)
}

/// [`has_permission_to`], converted into a 403 on failure - the same
/// "reuse the primitive, don't reinvent the check" pattern
/// `larust_auth::Policy`'s own `authorize_*` sugar methods already use
/// for `larust_auth::authorize`.
pub async fn authorize_permission<U: Authenticatable>(
    user: &U,
    permission: impl PermissionName,
) -> Result<(), AppError> {
    authorize(has_permission_to(user, permission).await?)
}

/// Laravel's `$user->isAdmin()`, without a magic `"admin"` string on
/// either side: [`has_role`] against whichever role `R` names as its
/// [`AdminRole::admin`]. `R` is turbofished at the call site
/// (`is_admin::<User, Role>(&user)`), or wrapped in a zero-argument
/// app-level helper the same way `demo`'s own `Post::can_manage` wraps
/// `has_permission_to` - see `larust-permissions`' own crate-level doc
/// comment for that pattern.
pub async fn is_admin<U: Authenticatable, R: AdminRole>(user: &U) -> Result<bool, AppError> {
    has_role(user, R::admin()).await
}

/// [`is_admin`], converted into a 403 on failure - same shape as
/// [`authorize_permission`].
pub async fn authorize_admin<U: Authenticatable, R: AdminRole>(user: &U) -> Result<(), AppError> {
    authorize(is_admin::<U, R>(user).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestUser {
        id: i64,
    }

    impl Authenticatable for TestUser {
        fn auth_id(&self) -> i64 {
            self.id
        }

        async fn find_for_auth(_id: i64) -> Result<Option<Self>, AppError> {
            unreachable!("not exercised by these tests")
        }
    }

    #[derive(Copy, Clone)]
    enum Role {
        Admin,
        Editor,
        /// Deliberately never [`create_role`]d - exercises the `NotFound`
        /// path on every write-side function that takes a role.
        Uncreated,
    }

    impl RoleName for Role {
        fn name(&self) -> &'static str {
            match self {
                Role::Admin => "admin",
                Role::Editor => "editor",
                Role::Uncreated => "uncreated",
            }
        }
    }

    impl AdminRole for Role {
        fn admin() -> Self {
            Role::Admin
        }
    }

    #[derive(Copy, Clone)]
    enum Permission {
        EditPosts,
        DeleteUsers,
    }

    impl PermissionName for Permission {
        fn name(&self) -> &'static str {
            match self {
                Permission::EditPosts => "edit-posts",
                Permission::DeleteUsers => "delete-users",
            }
        }
    }

    async fn connect_test_db() {
        let dir = tempfile::tempdir().unwrap().keep();
        let database_url = format!("sqlite://{}/test.sqlite", dir.display());
        larust_orm::connect(&database_url).await.unwrap();
    }

    /// All scenarios share one test function, not several - `larust_orm::
    /// connect()` sets a process-wide pool exactly once (a second call in
    /// the same test binary errors with "connect() called more than
    /// once"), the same constraint `larust-notifications`'s own test
    /// suite documents and works around. Each scenario uses its own,
    /// disjoint user ids so they can't interfere with each other despite
    /// sharing one table/connection.
    #[tokio::test]
    async fn permissions_crate_behaves_correctly_across_every_scenario() {
        connect_test_db().await;

        create_role(Role::Admin).await.unwrap();
        create_role(Role::Editor).await.unwrap();
        create_permission(Permission::EditPosts).await.unwrap();
        create_permission(Permission::DeleteUsers).await.unwrap();
        // create_* is idempotent - calling it again for the same name is
        // a no-op, not an error.
        create_role(Role::Admin).await.unwrap();

        // A role's permissions are inherited by anyone assigned that role.
        grant_role_permission(Role::Editor, Permission::EditPosts)
            .await
            .unwrap();
        let alice = TestUser { id: 1 };
        assert!(!has_role(&alice, Role::Editor).await.unwrap());
        assert!(!has_permission_to(&alice, Permission::EditPosts)
            .await
            .unwrap());
        assign_role(&alice, Role::Editor).await.unwrap();
        assert!(has_role(&alice, Role::Editor).await.unwrap());
        assert!(has_permission_to(&alice, Permission::EditPosts)
            .await
            .unwrap());
        // Alice was never granted delete-users, directly or via a role.
        assert!(!has_permission_to(&alice, Permission::DeleteUsers)
            .await
            .unwrap());

        // A direct grant works independently of any role.
        let bob = TestUser { id: 2 };
        assert!(!has_permission_to(&bob, Permission::DeleteUsers)
            .await
            .unwrap());
        give_permission_to(&bob, Permission::DeleteUsers)
            .await
            .unwrap();
        assert!(has_permission_to(&bob, Permission::DeleteUsers)
            .await
            .unwrap());
        assert!(!has_role(&bob, Role::Admin).await.unwrap());

        // Removing a role revokes the permissions it carried.
        remove_role(&alice, Role::Editor).await.unwrap();
        assert!(!has_role(&alice, Role::Editor).await.unwrap());
        assert!(!has_permission_to(&alice, Permission::EditPosts)
            .await
            .unwrap());
        // Removing a role the user never had is a legal no-op.
        remove_role(&alice, Role::Admin).await.unwrap();

        // authorize_permission mirrors has_permission_to as a 403.
        let carol = TestUser { id: 3 };
        assign_role(&carol, Role::Admin).await.unwrap();
        grant_role_permission(Role::Admin, Permission::DeleteUsers)
            .await
            .unwrap();
        authorize_permission(&carol, Permission::DeleteUsers)
            .await
            .unwrap();
        match authorize_permission(&carol, Permission::EditPosts).await {
            Err(AppError::Http { status, .. }) => {
                assert_eq!(status, larust_core::axum::http::StatusCode::FORBIDDEN);
            }
            Err(other) => panic!("expected AppError::Http{{FORBIDDEN, ..}}, got {other:?}"),
            Ok(()) => panic!("expected AppError::Http{{FORBIDDEN, ..}}, got Ok(())"),
        }

        // Assigning/granting a nonexistent name fails loudly (NotFound)
        // rather than silently seeding a stray row.
        let dave = TestUser { id: 4 };
        assert!(matches!(
            assign_role(&dave, Role::Uncreated).await,
            Err(AppError::NotFound)
        ));
        assert!(matches!(
            remove_role(&dave, Role::Uncreated).await,
            Err(AppError::NotFound)
        ));
        assert!(matches!(
            grant_role_permission(Role::Uncreated, Permission::EditPosts).await,
            Err(AppError::NotFound)
        ));
        // A read against an unrecognized role/permission name is `false`,
        // not an error - no write-side ambiguity to fail loudly about.
        assert!(!has_role(&dave, Role::Uncreated).await.unwrap());

        // is_admin/authorize_admin are has_role/authorize_permission under
        // a friendlier name, resolved through `AdminRole::admin()` rather
        // than a hardcoded "admin" string - carol was assigned Role::Admin
        // above, alice never was.
        assert!(is_admin::<_, Role>(&carol).await.unwrap());
        assert!(!is_admin::<_, Role>(&alice).await.unwrap());
        authorize_admin::<_, Role>(&carol).await.unwrap();
        match authorize_admin::<_, Role>(&alice).await {
            Err(AppError::Http { status, .. }) => {
                assert_eq!(status, larust_core::axum::http::StatusCode::FORBIDDEN);
            }
            Err(other) => panic!("expected AppError::Http{{FORBIDDEN, ..}}, got {other:?}"),
            Ok(()) => panic!("expected AppError::Http{{FORBIDDEN, ..}}, got Ok(())"),
        }

        spatie_storage_shares_a_laravel_apps_tables().await;
    }

    /// Spatie's schema, as `spatie/laravel-permission`'s migration creates it.
    const SPATIE_SCHEMA: [&str; 5] = [
        "CREATE TABLE spatie_roles (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, guard_name TEXT NOT NULL, created_at TEXT, updated_at TEXT, UNIQUE (name, guard_name))",
        "CREATE TABLE spatie_permissions (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, guard_name TEXT NOT NULL, created_at TEXT, updated_at TEXT, UNIQUE (name, guard_name))",
        "CREATE TABLE model_has_roles (role_id INTEGER NOT NULL, model_type TEXT NOT NULL, model_id INTEGER NOT NULL, PRIMARY KEY (role_id, model_id, model_type))",
        "CREATE TABLE model_has_permissions (permission_id INTEGER NOT NULL, model_type TEXT NOT NULL, model_id INTEGER NOT NULL, PRIMARY KEY (permission_id, model_id, model_type))",
        "CREATE TABLE role_has_permissions (permission_id INTEGER NOT NULL, role_id INTEGER NOT NULL, PRIMARY KEY (permission_id, role_id))",
    ];

    async fn table_names(pool: &AnyPool) -> Vec<String> {
        sqlx::query_as::<_, (String,)>(
            "SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name",
        )
        .fetch_all(pool)
        .await
        .unwrap()
        .into_iter()
        .map(|(name,)| name)
        .collect()
    }

    /// The Larust scenario above already created `roles`/`permissions` in
    /// this crate's own shape; Spatie's are swapped in under those names.
    /// Switches the process-wide [`Storage`], so it runs inside the crate's
    /// single test function rather than as a test of its own (a parallel
    /// test would see Spatie mode).
    async fn spatie_storage_shares_a_laravel_apps_tables() {
        let pool = larust_orm::pool().unwrap();
        for statement in SPATIE_SCHEMA {
            sqlx::query(statement).execute(pool).await.unwrap();
        }
        for statement in [
            "ALTER TABLE roles RENAME TO larust_roles",
            "ALTER TABLE permissions RENAME TO larust_permissions",
            "ALTER TABLE spatie_roles RENAME TO roles",
            "ALTER TABLE spatie_permissions RENAME TO permissions",
        ] {
            sqlx::query(statement).execute(pool).await.unwrap();
        }
        use_storage(Storage::Spatie {
            model_type: "App\\Models\\User",
            guard: "web",
        });
        let tables_before = table_names(pool).await;

        create_role(Role::Editor).await.unwrap();
        create_role(Role::Editor).await.unwrap();
        create_permission(Permission::EditPosts).await.unwrap();
        create_permission(Permission::DeleteUsers).await.unwrap();
        grant_role_permission(Role::Editor, Permission::EditPosts)
            .await
            .unwrap();

        let erin = TestUser { id: 10 };
        assign_role(&erin, Role::Editor).await.unwrap();
        assert!(has_role(&erin, Role::Editor).await.unwrap());
        assert!(has_permission_to(&erin, Permission::EditPosts)
            .await
            .unwrap());
        assert!(!has_permission_to(&erin, Permission::DeleteUsers)
            .await
            .unwrap());

        give_permission_to(&erin, Permission::DeleteUsers)
            .await
            .unwrap();
        assert!(has_permission_to(&erin, Permission::DeleteUsers)
            .await
            .unwrap());

        // Rows are written the way Laravel reads them.
        let (model_type, guard): (String, String) = sqlx::query_as(
            "SELECT mhr.model_type, r.guard_name FROM model_has_roles mhr JOIN roles r ON r.id = mhr.role_id WHERE mhr.model_id = 10",
        )
        .fetch_one(pool)
        .await
        .unwrap();
        assert_eq!(
            (model_type.as_str(), guard.as_str()),
            ("App\\Models\\User", "web")
        );

        // Another model with the same id, and another guard's same-named
        // permission, are not this user's.
        let frank = TestUser { id: 11 };
        sqlx::query("INSERT INTO model_has_roles (role_id, model_type, model_id) SELECT id, 'App\\Models\\Team', 11 FROM roles WHERE name = 'editor'")
            .execute(pool)
            .await
            .unwrap();
        assert!(!has_role(&frank, Role::Editor).await.unwrap());
        assert!(!has_permission_to(&frank, Permission::EditPosts)
            .await
            .unwrap());
        sqlx::query("INSERT INTO permissions (name, guard_name) VALUES ('edit-posts', 'api')")
            .execute(pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO model_has_permissions (permission_id, model_type, model_id) SELECT id, 'App\\Models\\User', 11 FROM permissions WHERE guard_name = 'api'")
            .execute(pool)
            .await
            .unwrap();
        assert!(!has_permission_to(&frank, Permission::EditPosts)
            .await
            .unwrap());

        remove_role(&erin, Role::Editor).await.unwrap();
        assert!(!has_role(&erin, Role::Editor).await.unwrap());
        assert!(!has_permission_to(&erin, Permission::EditPosts)
            .await
            .unwrap());

        // Spatie mode never creates a table.
        assert_eq!(table_names(pool).await, tables_before);
        use_storage(Storage::Larust);
    }
}
