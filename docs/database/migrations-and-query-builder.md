---
title: Migrations & the Query Builder
parent: Database
nav_order: 1
---

# Migrations & the Query Builder
{: .no_toc }

1. TOC
{:toc}

## Migrations are plain, forward-only SQL

```
database/migrations/
├── 0001_create_posts_table.sql
├── 0002_create_users_table.sql
└── 0003_create_comments_table.sql
```

```sql
-- 0001_create_posts_table.sql
CREATE TABLE posts (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL REFERENCES users(id),
    title TEXT NOT NULL
);
```

There's no PHP-class migration API, no `Schema::create(...)`/`Blueprint`
builder, and - the real, deliberate departure from Laravel - **no
`down()` method and no rollback**. Every migration is real SQL, applied
once, in order, by filename. `xr make:migration create_categories_table`
creates a new empty, correctly-numbered file for you to fill in.

```bash
xr migrate
```

```
Migrated: 0001_create_posts_table.sql
Migrated: 0002_create_users_table.sql
Migrated: 0003_create_comments_table.sql
```

Applies every migration that hasn't run yet, tracked the same way
Laravel's own migration table works - already-applied files are skipped
on the next run.

### No rollback - `xr migrate:fresh` instead

Laravel's `migrate:rollback` (undo the last batch via each migration's
`down()`) has no honest Larust equivalent, because there's no `down()`
anywhere in this codebase to run. What you get instead is the tool this
framework can actually stand behind:

```bash
xr migrate:fresh
```

Drops every table (except the framework's own `sessions` table - dropping
that out from under an already-running server's session middleware would
break every logged-in user with no recovery short of a restart) and
reapplies every migration from scratch. It's a fresh start, not a
targeted undo - reach for it in local dev, not as a production rollback
tool.

## The Query Builder

`#[derive(Model)]` gives every model a `::query()` entry point into a
small, chainable `QueryBuilder<T>`:

```rust
let recent_posts = Post::query()
    .where_eq("user_id", user.id)
    .latest("id")
    .paginate(20)
    .await?;

let drafts_and_published = Post::query()
    .where_in("status", vec!["draft", "published"])
    .get()
    .await?;

let exists = Post::query().where_eq("title", &title).exists().await?;

// Richer comparisons, OR, parenthesized groups, reusable scopes, and a
// subquery filter in place of a real JOIN:
let popular_from_country = Post::query()
    .where_op(Post::VOTES, Op::Gt, 10i64)
    .scope(Post::published)
    .where_in_query(Post::USER_ID, User::ID, User::query().where_eq(User::COUNTRY_ID, 1i64))
    .order_by(Post::VOTES, Order::Desc)
    .limit(20)
    .get()
    .await?;
```

| Method | Does |
|---|---|
| `.where_eq(column, value)` | `WHERE column = value` |
| `.where_op(column, op, value)` | `WHERE column <op> value` - `Op::{Ne,Gt,Gte,Lt,Lte,Like}` |
| `.where_null(column)` / `.where_not_null(column)` | `WHERE column IS [NOT] NULL` |
| `.where_in(column, values)` | `WHERE column IN (...)` - safe against an empty `Vec` (a plain `IN ()` is a SQL syntax error on SQLite; this handles it) |
| `.or_where_eq`/`.or_where_op`/`.or_where_in`/`.or_where_null` | Same as their non-`or_` siblings, joined with `OR` instead of `AND` |
| `.where_group(\|q\| ...)` / `.or_where_group(\|q\| ...)` | A parenthesized `(...)` sub-clause - only `q`'s own added conditions become the group's contents |
| `.scope(function)` | A reusable, named `WHERE` preset (Eloquent's local scopes) - automatically parenthesized only if the scope itself uses `OR`, so it can never leak precedence into the rest of the query |
| `.where_in_query(column, sub_column, sub_builder)` | `WHERE column IN (SELECT sub_column FROM ... [WHERE ...])` - a subquery filter against another model's table; the deliberate stand-in for a real `JOIN` (see below) |
| `.latest(column)` / `.oldest(column)` / `.order_by(column, Order)` | `ORDER BY` - each call adds a sort key, same as chaining Eloquent's `->orderBy(...)` |
| `.limit(n)` | Caps the row count, independent of `.paginate(...)` |
| `.get()` | Runs the query, returns every matching row |
| `.first()` | Runs the query, returns `Option<T>` |
| `.paginate(per_page)` | `.get()` with a `LIMIT` applied |
| `.count()` | `SELECT COUNT(*)` over the same `WHERE` clause |
| `.exists()` | Checks for a matching row with an SQL `EXISTS` expression |

Use `.get_on(&pool)`, `.first_on(&pool)` or `.count_on(&pool)` to supply
an explicit pool. A [test transaction](../../testing) also overrides the
default connection for the duration of its task.

### SQLite reads

When `get()` and `paginate(n)` fall back to the native SQLite SQLx pool,
they fetch rows in batches of up to 128. The resulting vector still holds
every matching model. Models that implement `FromRow<SqliteRow>` can use
`.get_sqlite_fast()` to request native SQLx decoding directly. Filters
remain bound parameters, and soft deletes and scoped pools still apply.

`DB_SQLITE_READERS=5` sets the maximum connections **per read pool** at
startup. Valid values range from 1 to 1024. It controls the generic pool
for fallback and explicit queries, the lazy native SQLx pool, and the
dedicated workers, which have a maximum of 32 connections.
The single writer stays separate. MySQL and PostgreSQL ignore this setting.

### Dedicated SQLite read workers

Ordinary file-backed SQLite models use dedicated read workers by default
for `get()`, `paginate()`, and `first()`, including `Model::find()`. Workers
run a complete query and return its rows together. Larust decodes each
model with its existing `FromRow<AnyRow>` implementation. Model lists use
a shared text buffer per result and reuse each decoder slot when its
previous value is no longer referenced. Workers start on the first
eligible read.
They use `DB_SQLITE_READERS` up to 32 workers. Explicit or scoped pools,
connection URLs with custom parameters, computed columns, and result sets
that exceed the worker's 1 MiB buffer budget use the existing SQLx path.
Eligible `count()` and `exists()` queries also use the workers. Each call
runs a live query with the builder's filters and soft deletes.
`exists()` reads a scalar and skips model decoding. Like `first()`, it
checks for a match regardless of a previously set builder limit.
`first_on(pool)`, `count_on(pool)`, scoped pools, and other backends use
their existing SQLx connections.

The SQLite feature also exposes `SqliteReadPool` for fixed, high-traffic
queries that return a custom response. Open a single custom pool after
the ORM has opened the database and configured WAL, and keep it in
application state. The fastest posts benchmark serializes from borrowed
SQLite rows within the worker, so it skips allocating model objects.

For a hot model query, `get_sqlite_decoded` and `first_sqlite_decoded`
accept a native SQLite row decoder. The decoder runs on the worker and
returns only the finished models. It should match the model's existing
`FromRow` behavior. If no worker is available, these methods use the
normal ORM decoder. Access columns by name to keep the decoder
independent of the table's column order.

```rust
let posts = Post::query()
    .where_eq("user_id", user_id)
    .oldest("id")
    .limit(25)
    .get_sqlite_decoded(|row| {
        Ok(Post {
            id: row.get("id")?,
            user_id: row.get("user_id")?,
            title: row.get("title")?,
            content: row.get("content")?,
        })
    })
    .await?;
```

For an endpoint that needs only a JSON list, use `get_sqlite_json` on
the same query builder. Provide a nonnegative `limit`, and project each
row into the public response shape using `JsonArray::push`. The returned
bytes can be sent with `Content-Type: application/json`. If the method
returns `None`, run the same query with `get()` and serialize the same
projection. The projection controls which fields are exposed. It should
include only fields intended for the API response.

```rust
use larust_support::AppError;

let query = Post::query().where_eq("user_id", user_id).oldest("id").limit(25);
let bytes = match query.get_sqlite_json(|row, output| {
    let value = row.get_ref("title")
        .map_err(|error| AppError::Internal(Box::new(error)))?;
    let title = value.as_str()
        .map_err(|error| AppError::Internal(Box::new(error)))?;
    output.push(&title)
}).await? {
    Some(bytes) => bytes,
    None => {
        let posts = query.get().await?;
        let titles: Vec<_> = posts.iter().map(|post| post.title.as_str()).collect();
        serde_json::to_vec(&titles).map_err(|error| AppError::Internal(Box::new(error)))?
    }
};
```

```rust
use larust_support::orm::sqlite_reads::SqliteReadPool;

let readers = SqliteReadPool::open("database/database.sqlite", 5).await?;
// In a request handler, use the pool from application state.
let post_id = 42_i64;
let title: String = readers.read(move |db| {
    db.prepare_cached("SELECT title FROM posts WHERE id = ?1")
        .and_then(|mut stmt| stmt.query_row([post_id], |row| row.get(0)))
        .map_err(|err| larust_core::AppError::Internal(Box::new(err)))
}).await?;
```

The pool uses a bounded queue and separate read-only connections. Use it
for file-backed SQLite queries outside SQLx transactions. A worker sees
committed changes and cannot read a transaction's uncommitted writes.
This API runs the SQL you provide, so include any authorization and
soft-delete predicates the endpoint needs. See the
[throughput results](../../benchmarks/posts-list-comparison/matched/THROUGHPUT.md).

### Upgrading an existing app

SQLx 0.9.1 requires Rust 1.94 or newer. Use SQLx 0.9.1 for the app's
direct dependency and keep the same driver features. The framework and
app must use the same SQLx version for their model derives. While testing
this checkout before release, generate apps with `xr new --workspace <larust-checkout>`
so they resolve the local framework crates. Check `cargo tree -i libsqlite3-sys` for SQLite apps. This workspace
uses 0.40.0. An old lockfile can retain an earlier engine. To match the
tested engine run `cargo update -p libsqlite3-sys --precise 0.40.0` if the
other dependencies permit it. SQLx 0.9 requires trusted SQL strings.
Keep values in bind parameters and check dynamic identifiers before
using `sqlx::AssertSqlSafe` for generated statements.

### MySQL TINYINT columns

SQLx 0.9.1's MySQL `Any` adapter cannot decode `TINYINT` columns,
including MySQL's `BOOLEAN` alias for `TINYINT(1)`. Selecting such a
column through the Larust ORM can fail before the model decodes. For
existing schemas, project the column as `CAST(column_name AS SIGNED)`
and decode it as `i64`. For new numeric fields, use a supported signed
integer type such as `SMALLINT`. The MariaDB list benchmark uses
`BIGINT` and `VARCHAR` columns.

### Optional release build setting

SQLite memory accounting remains enabled by default. To benchmark a release
without it, set `XR_SQLITE_MEMSTATUS=false` in the shell before running
`xr optimize` or `xr deploy` for a web application. The CLI passes
`SQLITE_DEFAULT_MEMSTATUS=0` to bundled SQLite at compile time. This affects
every SQLite connection in the binary and disables SQLite's memory statistics
and soft and hard heap limits. Keep the default if you rely on those controls.
Avoid setting the same option through `LIBSQLITE3_FLAGS`. Unset the variable
and rebuild to restore the default. Debug builds and external SQLite
libraries do not use this CLI setting.

### Why `where_in_query`, not a real `JOIN`

Still intentionally smaller than Eloquent's query builder in one
specific way: there's no query-builder-level `JOIN`. `QueryBuilder`
decodes every row with `SELECT *` into one `sqlx::FromRow` struct, and
its column constants (`Post::TITLE`) are bare, unqualified names - both
assumptions a real multi-table `JOIN` would break (an ambiguous `id`
column, an ambiguous bare column name shared by two tables) without a
breaking redesign (a qualified `Column { table, name }` type everywhere
instead of a plain `&'static str`). `.where_in_query(...)` covers the
same "filter by a related table's rows" need (Eloquent's `whereHas`,
and what `hasManyThrough` is built on) with neither problem, since its
subquery still only ever returns one column. For anything this doesn't
cover either, drop to a real query directly:
`larust_support::orm::sqlx::query_as(...)` against `larust_support::orm::pool()?`
is a first-class, fully supported escape hatch, not a workaround - see
`PostController::destroy`'s own pivot-table cleanup in the reference app
for a real example of reaching for it.

## Next

[Models & Relationships](../../database/models-and-relationships) covers `#[derive(Model)]`
itself - fields, relationships, and eager loading.
