# Gotchas

Non-obvious constraints discovered while building this framework, each of
which cost real debugging time the first time around. Read the relevant
entry before you go digging if something in this area breaks mysteriously.

## axum's `FromRequest`/`FromRequestParts` require `#[async_trait]` on impls

**Symptom:** implementing `FromRequest`/`FromRequestParts` with a plain
native `async fn` fails with `E0195: lifetime parameters or bounds on
associated function do not match the trait declaration`, even though the
signature looks identical to the trait's.

**Why:** `axum-core` declares both traits with `#[async_trait]` (the
`async-trait` crate's macro), *not* native async-fn-in-traits - confirmed
by reading `axum-core`'s source directly (`FromRequest`/`FromRequestParts`
in `axum-core-0.4.5/src/extract/mod.rs`). `#[async_trait]` desugars the
trait's methods into a different shape (returning
`Pin<Box<dyn Future + Send>>`) than what native async-fn-in-traits produces,
and Rust requires the impl to structurally match. The error message doesn't
mention `async_trait` at all - it just looks like an unrelated lifetime
mismatch, which is what makes this one worth documenting.

**Fix:** every generated (or hand-written) `impl FromRequest`/
`FromRequestParts` needs `#[::larust_support::axum::async_trait]` directly
above it. All three of `larust-macros`' generated impls
(`form_request.rs`, `model.rs`'s route-model-binding impl) already do this
- if you add a fourth, don't forget it.

This was originally going to be solved with a *blanket* impl
(`impl<S, T: SomeLocalTrait> FromRequest<S> for T`) to avoid needing
`#[async_trait]` in every macro's generated code - that hits a *different*
wall (`E0210`, Rust's orphan rule: you can't implement a foreign trait for
a fully generic type parameter). Each concrete generated struct needs its
own impl; there's no way to centralize this into one hand-written blanket
impl.

## `.blade.xr` directive scanning has no idea what a JS/HTML comment is (fixed)

**Symptom (historical):** a `.blade.xr` template failed to compile with a
confusing parser error (`expected '(', found 't'`, or a mismatched-closer/
unexpected-end-of-template error) whose message didn't obviously point at
the real cause - especially inside a `<script>` block that otherwise looked
syntactically fine.

**Why:** `larust-view`'s parser (`find_next_at_directive`) finds the next
directive by scanning raw template text for a literal `@` immediately
followed by a known keyword. It originally had no concept of JS/HTML
comments or string literals in embedded `<script>` blocks (Blade-style
`{{-- --}}` comments were always skipped correctly - this was specifically
about raw `//`, `/* */`, and `<!-- -->` comments). Writing an explanatory
code comment like `// see @push('head') for how this works` or `// this is
a @wire-mounted template` inside a `<script>` block got parsed exactly
like a real `@push(...)`/`@wire` directive sitting in that position,
consuming everything after it looking for a matching closer (`@endpush`)
or a `(` it never finds. This is exactly what happened writing the doc
comment above the Trix upload-wiring script in
`demo/resources/views/components/post-form.blade.xr` - a comment
mentioning `@push('head')` and `@live` (this directive's name at the time)
by name broke the whole template.

**Fix:** `find_next_at_directive` now tracks whether each candidate `@` sits
inside a `<script>...</script>` region (scanning `<script`/`</script`
boundaries per-candidate, not off a single stale flag, so a `<script>` tag
that's still unconsumed in the very slice being scanned is accounted for)
and, only within that region, runs a small state-machine
(`is_inside_a_comment`) that recognizes `//` line comments, `/* */` block
comments, and `'`/`"`/`` ` `` string literals (with basic backslash-escape
handling, so a URL like `"https://example.com"` doesn't get misread as a
comment start). `<!-- -->` HTML comments are recognized everywhere, not
just inside `<script>`. This is deliberately scoped to `<script>` blocks
only - detecting `//` globally would be worse, since it would silently
truncate ordinary page prose after any URL containing `//`. It's also
deliberately not a full JS tokenizer: regex literals (`/pattern/` vs.
division) are not disambiguated, so a directive keyword inside a regex
literal in a `<script>` block can still be misparsed - a known, accepted
limitation. `post-form.blade.xr`'s comment above the Trix upload script has
been reverted back to its natural wording (mentioning `@push('head')` and
`@wire` literally) as a living regression check.

## `tower-sessions`' axum integration is a default feature you can silently disable

**Symptom:** `Session` (from `tower_sessions`) fails to satisfy `Handler`/
extractor bounds with a confusing "trait not implemented" error, even
though the crate is a direct dependency and the code looks right.

**Why:** `tower-sessions`' `Cargo.toml` gates its `FromRequestParts` impl
for `Session` behind an `axum-core` Cargo feature - which **is** enabled by
default, but only if you don't pass `default-features = false`. The
original dependency declaration did exactly that (to explicitly opt into
just `memory-store`), which silently dropped `axum-core` along with every
other default feature.

**Fix:** don't disable default features on `tower-sessions` unless you
re-enable `axum-core` explicitly. Current declaration is just
`tower-sessions = "0.13"` (workspace `Cargo.toml`) - defaults include both
`axum-core` and `memory-store`, which is exactly what's needed.

## `-> impl Trait { todo!() }` is a hard compile error under current rustc

**Symptom:** a function with an opaque return type (`impl IntoResponse`,
`impl Future<...>`, etc.) whose body is just `todo!()` (or any other
diverging expression with nothing else to constrain the type) fails with
`error: this function depends on never type fallback being ()`, denied by
default under `rust_2024_compatibility`.

**Why:** `todo!()` has type `!` (never). When the return type is opaque,
the compiler has to decide what concrete type the opaque type resolves to
- historically it silently defaulted to `()`, but that "never type
fallback" behavior is changing in a future edition, so relying on it is now
a deny-by-default lint. A *concrete* return type doesn't hit this at all,
because there's no inference - `todo!()` coerces directly to whatever
concrete type is named, no fallback involved.

**Fix:** scaffolded/generated stub methods use concrete placeholder return
types (`&'static str`, not `impl IntoResponse`) specifically to avoid this.
See `RESOURCE_CONTROLLER_TEMPLATE` in `crates/larust-cli/src/generate.rs`
for the comment and the fix in place. If you add a new generator template
with `todo!()` stub bodies, use a concrete return type.

## `Router::middleware()`'s call order is inverted from axum's raw `.layer()` order - on purpose

**What:** axum's own semantics: `router.layer(A).layer(B)` makes `B`
outermost (`B` runs first on the way in, last on the way out). Laravel
developers expect the opposite - middleware array order *is* execution
order. `Router::middleware()` (`crates/larust-http/src/route.rs`) applies
its accumulated middleware list **in reverse** specifically to invert this,
so `.middleware(A).middleware(B)` means `A` runs first, matching what a
Laravel developer would expect from `['A', 'B']`.

**Why this needed a fix once already:** the first version applied the list
in registration order, which - given axum's real semantics - actually made
the *last*-registered middleware outermost/run-first, silently backwards
from what the doc comment claimed. Caught by an M5 review with an
empirical two-middleware-ordering test
(`crates/larust-http/tests/middleware_dsl.rs`,
`middleware_call_order_is_execution_order`) - if you touch
`Router::into_axum_router()`'s middleware-application loop, that test
should be your regression check.

`Router::with_sessions()` is unaffected by this - it's tracked as a
separate `bool`/layer applied unconditionally *after* (outside) the
middleware loop, so it's always outermost regardless of call order relative
to `.middleware()`. Both orderings are tested.

## `OnceLock`-backed process-wide state means one `connect()`/`into_axum_router()` per test *process*

**What:** `larust_orm::pool()` (the sqlx connection pool) and
`larust_http::resolve_route_name` (the named-route registry) are both
backed by a `static ... OnceLock<...>`, set once by `connect()`/
`into_axum_router()` respectively. A second call in the same process either
errors (`pool`) or is silently ignored with a `tracing::warn!` (route
names) - see the doc comments on `larust_orm::connect` and
`larust_http::route::publish_route_names`.

**What this means for tests:** every `#[tokio::test]` function in the
*same file* runs in the same process (each `tests/*.rs` file compiles to
its own binary, but all `#[tokio::test]` fns within one file share that
one process/binary). Two tests in the same file that both call
`larust_orm::connect(...)` (even with different, unrelated temp databases)
will have the second one fail with `"connect() called more than once"`.

**Fix, in order of preference:**
1. Put everything one test needs to verify into a **single** `#[tokio::test]`
   function (see `crates/larust-orm/tests/integration.rs`,
   `crates/larust-macros/tests/model.rs` - several assertions, one test fn).
2. If you genuinely need separate test functions, put each one in its
   **own file** under `tests/` (see `crates/larust-macros/tests/
   model_no_insertable_fields.rs` vs. `model_raw_identifier_field.rs` -
   these started as one file with two `#[tokio::test]` fns and had to be
   split for exactly this reason).

## `PathBuf::join` silently discards the base if the joined segment looks absolute

**What:** `base.join(segment)` - if `segment` is itself an absolute path
(or looks like one, e.g. starts with `/` or a drive letter), the result is
`segment` *alone*; `base` is dropped entirely, per the documented behavior
of `Path::join`.

**Where this mattered:** `view!`'s template-path resolution
(`crates/larust-macros/src/view.rs`, `template_path`) builds a path from
`CARGO_MANIFEST_DIR` joined with a dotted template name. A template name
containing `/` (which the dot-to-slash substitution wouldn't produce, but
nothing else prevented) could resolve outside `resources/views` entirely.
The actual risk here is low - `view!`'s template name argument is always a
compile-time string literal in the app's own source, i.e. something the
*developer* wrote, not runtime/attacker input - but `template_path` now
explicitly rejects any name containing `/` or `\` before the join, both to
keep the error message honest ("invalid template name" instead of a
confusing file-not-found for a path that silently went somewhere else) and
as defense-in-depth if that trust boundary ever changes.

## Cargo supports dev-dependency cycles - `larust-macros` ↔ `larust-support`

`larust-macros` has `larust-support` as a **dev-dependency** (used only by
its own `tests/*.rs`, to test macro-generated code through the same
re-export path real apps use). `larust-support` has `larust-macros` as a
**normal** dependency (to re-export the derive macros). This is a genuine
cycle, and it builds correctly, because Cargo specifically permits cycles
that are only closed through a dev-dependency edge - the normal (non-test)
build of `larust-macros` never needs `larust-support` at all, so there's no
real circularity in what's needed to produce the proc-macro's own compiled
artifact. If this ever stops working after a Cargo upgrade, that's the
mechanism to understand first.

## Rust-identifier validation must check keyword collisions on *every* case-transformed form, not just the raw input

**What:** `xr make:*`'s name validation (`crates/larust-cli/src/generate.rs`,
`validate_identifier`) checks the raw name against Rust's keyword list
*and* its `to_snake_case()` form. A name like `Type` is perfectly
charset-valid and isn't itself a keyword - but `to_snake_case("Type")` is
`"type"`, which becomes `pub mod type;` (a syntax error) once it's used as
a module name. This is exactly the kind of bug that charset-only validation
misses, and it slipped through the first version of this check.

## Generated-but-unwired Rust code produces dead-code warnings - this is expected, not a bug

Running `xr make:controller Foo --resource` and then *not* wiring `Foo`
into any route produces `warning: struct 'Foo' is never constructed` (and
similar for its methods) under `cargo build`, and under `cargo clippy -- -D
warnings` that becomes a hard failure. This is inherent to how Rust's
dead-code analysis works for binary crates (there's no "external consumer"
that could make a `pub` item in a bin crate obviously live) - it isn't
something the CLI generators can suppress, and Laravel developers won't
have run into the equivalent (PHP doesn't dead-code-analyze unused
controller methods). The expected workflow is: generate, then wire up
before running strict clippy - same as any other Rust codegen tool.

## Native async-fn-in-traits doesn't propagate `Send` on the returned future

**Symptom:** a trait declared with a plain `async fn` compiles fine on its
own, but a caller that boxes the resulting future into a `Pin<Box<dyn
Future<...> + Send>>` (which is exactly what `#[async_trait]`-declared
traits like axum-core's `FromRequestParts` do internally) fails with
`` `impl Future<Output = ...>` cannot be sent between threads safely``,
pointing at the trait method's body rather than anything that looks wrong
at the call site.

**Why:** native async-fn-in-traits (stable since Rust 1.75) desugars to an
associated `-> impl Future<Output = T>` return type, but - unlike a
hand-written `-> impl Future<...> + Send` - it does **not** automatically
add a `Send` bound on that opaque future, even when every value the future
captures is itself `Send`. Whether the future ends up `Send` in practice
depends on the implementation, and the trait *declaration* gives callers no
guarantee either way.

**Where this hit:** `larust_auth::Authenticatable::find_for_auth` is
called from inside `Auth<U>`'s `FromRequestParts` impl
(`crates/larust-auth/src/extractor.rs`), which - per the `#[async_trait]`
requirement documented above - needs to produce a `Send` future. A first
version declared `find_for_auth` as a plain `async fn` and hit exactly this
error.

**Fix:** declare the trait method as `fn find_for_auth(id: i64) -> impl
std::future::Future<Output = Result<Option<Self>, AppError>> + Send;`
instead of `async fn find_for_auth(...) -> ...`. This does **not** change
how an *implementation* is written - `async fn find_for_auth(id: i64) ->
Result<Option<Self>, AppError> { Self::find(id).await }` still satisfies
this signature and is exactly what `xr new --auth`'s generated `User`
model uses - only the trait's own declaration needs the explicit
`-> impl Future<...> + Send` spelling. Verified with a real integration
test (`crates/larust-auth/tests/guard.rs`) exercising a plain-`async fn`
implementation end-to-end through a live router.

## `argon2::password_hash::Error` and `tower_sessions::Session`'s extractor `Rejection` aren't real `Error` types

**Symptom:** `AppError::Internal(Box::new(source))` fails to compile with
`` the trait `std::error::Error` is not implemented for `...` `` for two
specific error sources: `argon2::password_hash::Error` (returned by
`Argon2::hash_password`/`verify_password`/`PasswordHash::new`) and
`tower_sessions::Session`'s own `FromRequestParts::Rejection`, which is
the plain tuple `(StatusCode, &'static str)`, not an error type at all.

**Why:** `AppError::Internal` wraps `Box<dyn std::error::Error + Send +
Sync>` - the box coercion requires the source type to actually implement
`std::error::Error`. `password_hash::Error` is a minimal, `no_std`-friendly
error type that deliberately doesn't pull in `std::error::Error` as a
dependency; `Session`'s `Rejection` is just `(StatusCode, &'static str)`
(it only ever fires if `SessionManagerLayer` isn't installed on the
router - a developer misconfiguration, not something with its own error
type).

**Fix, both in `crates/larust-auth/src/`:** wrap the `Display` output (or,
for the tuple, its message field) in a real `Error` impl before boxing -
`std::io::Error::other(source.to_string())` for `password_hash::Error`
(`hash.rs`), `std::io::Error::other(message)` for the `Session` rejection
tuple (`extractor.rs`). This is the same pattern
`larust_support::redirect::route` already used for a different
`Display`-only error (a missing route name) - not a new idiom, just a
second, unrelated place it was needed. Every *other* `tower_sessions::
Session` method used in this codebase (`.insert`/`.get`/`.remove`/
`.flush`/`.cycle_id`) returns `tower_sessions::session::Error`, which
*does* implement `std::error::Error` via `thiserror` - those go into
`AppError::Internal` directly, no wrapping needed. Don't assume every
tower-sessions error needs this treatment; only the two specific cases
above do.

## `clippy::permissions_set_readonly_false` - restore captured permissions, don't construct fresh ones

**Symptom:** `perms.set_readonly(false); std::fs::set_permissions(path,
perms)` - previously-clean test cleanup code - starts failing
`cargo clippy -- -D warnings` with `call to 'set_readonly' with argument
'false'` after a toolchain/clippy upgrade, even though nothing in the
project changed.

**Why:** `Permissions::set_readonly(false)` doesn't just clear the
readonly bit - on Unix it's documented to set the full permission mode to
world-writable (0o666/0o777 territory), which is almost never actually
what test cleanup code wants; it just wants back whatever the permissions
were *before* the test made the file readonly. Clippy added a lint for
this pattern relatively recently, and it's version-gated, so this can show
up as a "sudden" failure on an unrelated file after nothing but a `rustc`/
clippy version bump - worth recognizing rather than assuming a real
regression was introduced.

**Fix:** capture the original `Permissions` value before mutating it, and
restore that exact value afterward, instead of constructing a new
`Permissions` via `set_readonly(false)`:
```rust
let original = std::fs::metadata(&path).unwrap().permissions();
let mut readonly = original.clone();
readonly.set_readonly(true);
std::fs::set_permissions(&path, readonly).unwrap();
// ... exercise the readonly-triggered failure path ...
std::fs::set_permissions(&path, original).unwrap(); // restore, don't reconstruct
```
See `crates/larust-cli/src/generate.rs`'s
`generate_file_cleans_up_orphaned_rs_file_if_mod_rs_write_fails` test.

## `Router::group()` used to silently drop a sub-router's own middleware

**What:** before the group-scoped middleware mechanism existed,
`Router::group(prefix, build)` only pulled `entries` out of the `Router`
built by `build` - any `.middleware(...)` calls made inside that closure
were completely discarded, no warning, no error. Laravel-style
`Route::middleware('auth')->group(...)` scoping was simply impossible;
only a global `Router::middleware()` (applied to literally every route)
existed.

**Why this mattered enough to fix:** v0.2's `auth`/`guest` middleware
needs to protect *some* routes, not the whole app - global-only middleware
(fine for CSRF) wasn't good enough. See
[ARCHITECTURE.md](ARCHITECTURE.md#group-scoped-middleware) for how the fix
works (per-entry `MethodRouter::layer` application instead of one
`axum::Router::layer` call) - if you're touching `Router::group`/
`Router::middleware`/`Router::into_axum_router`, the composition rules are
tested directly in `crates/larust-http/tests/middleware_dsl.rs`
(nesting, sibling groups, and call-order independence all have dedicated
tests specifically because this was easy to get subtly wrong once).

## A short-circuited "user not found" check is a timing side-channel, even with an identical error message

**What:** the naive version of a login handler looks like:
```rust
let user = User::query().where_eq(User::EMAIL, email).first().await?;
let authenticated = match &user {
    Some(user) => verify_password(&user.password_hash, &password)?,
    None => false,
};
```
Both branches show the client the exact same error message on failure
("Those credentials don't match our records.") - which correctly avoids
*content*-based user enumeration (an attacker can't tell from the response
body whether an email is registered). But the `None` branch returns
essentially instantly, while the `Some` branch pays Argon2's deliberately
expensive hashing cost (hundreds of milliseconds by design) before
comparing - so an attacker measuring response *latency* instead of content
can still enumerate registered emails, one timing sample at a time.

**Fix:** always pay the hashing cost, even when no user was found - run
`verify_password` against a fixed dummy hash (computed once, lazily, via
`OnceLock`, not per-request) in the `None` branch, discarding the result:
```rust
None => {
    verify_password(dummy_password_hash(), &password)?;
    false
}
```
See `AuthController::login` in `crates/larust-cli/src/scaffold.rs`'s
`AUTH_CONTROLLER_RS`. Verified empirically: `curl -w '%{time_total}'`
against a nonexistent email takes the same real, measurable Argon2-hashing
time as a wrong-password attempt against a real account, not a
near-instant response.

## `format_ident!`/`proc_macro2::Ident::new` panics on illegal input - never feed it unvalidated user text

**Symptom:** a proc-macro that accepts a free-text string from an
attribute (not a struct/field name `syn` already validated by parsing the
item itself) and later does `format_ident!("{}", that_string)` in codegen
crashes the whole `rustc` invocation with `proc-macro derive panicked:
"..." is not a valid identifier` instead of a clean, spanned
`syn::Error` - a much worse failure mode for a macro user than a normal
compile error.

**Where this hit:** `#[has_many(...)]`/`#[has_one(...)]`/
`#[belongs_to(...)]`'s optional `method = "..."` override
(`crates/larust-macros/src/relations.rs`) takes an arbitrary string
literal and originally passed it straight into `format_ident!` when
resolving the generated method's name. `#[belongs_to(User, foreign_key =
"user_id", method = "123bad")]` (or an empty string, or a string
containing whitespace, or a Rust keyword) panicked the macro rather than
producing an error pointing at the bad `method = "..."` value. This is
different from `#[route_key("...")]`'s superficially similar
`format_ident!` call elsewhere in `model.rs` - that one is safe *only*
because the string is first checked to match an actual struct field name,
which guarantees it's already identifier-shaped; a genuinely free-text
attribute value has no such guarantee.

**Fix:** validate with `syn::parse_str::<syn::Ident>(value)` *before* ever
calling `format_ident!`, converting a parse failure into a `syn::Error`
spanned on the original attribute value - `relations.rs`'s `parse_ident`
does this for `method = "..."` (see `crates/larust-macros/src/relations.rs`
and its `parse_relation_attrs_rejects_an_invalid_method_identifier_cleanly`
test). General rule for this codebase: any proc-macro attribute value that
becomes an identifier in generated code and isn't *already* guaranteed
identifier-shaped by some other check needs this validation - don't assume
`format_ident!` fails gracefully, because it doesn't.

## SQLite doesn't validate a `REFERENCES` constraint's target table exists until DML time, not `CREATE TABLE` time

**What:** `xr new --auth`'s posts migration (`0001_create_posts_table.sql`)
declares `user_id INTEGER NOT NULL REFERENCES users(id)`, but the users
table isn't created until the *next* migration
(`0002_create_users_table.sql`) - i.e. the referenced table doesn't exist
yet at the moment the referencing `CREATE TABLE` statement runs.

**Why this is fine, not a bug:** SQLite parses and stores a `REFERENCES`
clause at `CREATE TABLE` time without checking the referenced table
exists - enforcement only happens at `INSERT`/`UPDATE` time (and only
because `larust_orm::pool()` turns `PRAGMA foreign_keys = ON`), by which
point both migrations have already run. Verified empirically:
`cargo run -- migrate` against a fresh database applies both migration
files with no error, in filename order, posts before users. This is
SQLite-specific behavior - some other databases (Postgres, for one) reject
a forward-referencing `FOREIGN KEY` constraint at `CREATE TABLE` time
outright, so if `larust-orm` ever grows a non-SQLite backend, this exact
migration ordering would need revisiting (either renumbering so the
referenced table's migration runs first, or deferring constraint
validation explicitly).

## `"col" IN ()` is a SQL syntax error in SQLite, not an empty-result query

**What:** building a `WHERE column IN (...)` clause with a *dynamic* list
of values - the natural way to batch-fetch related rows for a whole
collection at once (`QueryBuilder::where_in`,
`crates/larust-orm/src/query_builder.rs`) - has one edge case that's easy
to miss until it's hit: an **empty** value list. `"id" IN ()` isn't valid
SQLite syntax at all; it's a query-time error, not a query that correctly
returns zero rows.

**Why this is a real case, not a hypothetical:** relationship batch
loaders (`load_*`, `crates/larust-macros/src/relations.rs`) are built
directly on `where_in`, and calling one with an empty input slice
(`User::load_posts(&[])`) is completely ordinary - an empty list view, a
page with no rows yet, etc. If `where_in` naively rendered `IN
(#{placeholders})` from a `Vec` with zero elements, that call would fail
with a SQL syntax error instead of returning an empty map, which would be
a genuinely confusing failure mode (the caller did nothing wrong; the
*input being empty* is exactly the condition that should make this cheap
and trivially correct).

**Fix:** `QueryBuilder`'s internal `render_condition` special-cases an
empty `Condition::In` list, rendering `1=0` (a clause that's always false,
so the query returns zero rows) instead of attempting `IN ()`. Covered by
a dedicated unit test
(`where_in_with_an_empty_list_renders_an_always_false_condition`) and a
real-SQLite integration test - if you're touching `where_in`/
`render_condition`, keep this case covered; it's the kind of thing that
works in every manual test until someone's input collection happens to be
empty in production.

## A raw-identifier-escaped Rust field name (`r#type`) must never leak into a SQL string, even though it must appear in generated field-access code

**What:** a column/field name that collides with a Rust keyword (`type`,
`move`, ...) needs *two different spellings* depending on where it's used
in generated code: `r#type` when spliced as a Rust field-access expression
(`item.r#type` - the raw-identifier prefix is required Rust syntax here),
but plain `type` when spliced as a SQL string (`WHERE "type" = ?` - the
actual database column is named `type`, not `r#type`; SQLite has never
heard of Rust's raw-identifier escaping).

**Where this hit:** relationship batch loaders' `related_key`/`foreign_key`
handling (`crates/larust-macros/src/relations.rs`) needed both spellings
of the same name - the SQL role (`where_in(#related_key_column, ids)`) and
the field-access role (`item.#related_key`, to group fetched rows by their
own id). An early version derived the SQL-string form by calling
`.to_string()` on the *already-parsed* `syn::Ident` - which, for a raw
identifier, **includes the `r#` prefix** (`r#type.to_string() ==
"r#type"`), silently producing `WHERE "r#type" = ?` instead of `WHERE
"type" = ?`.

**Why this failed silently instead of loudly:** SQLite's legacy
double-quoted-identifier fallback treats an unrecognized quoted identifier
as a string literal rather than raising "no such column" - so `"r#type"`
in a `WHERE` clause doesn't error, it just silently compares every row's
`type` column against the *string* `"r#type"`, matching nothing. A batch
loader hitting this returns `Ok(HashMap::new())` - a clean, successful,
completely empty result. No panic, no error, no clue. This is worse than
either code path Rust developers usually expect: it's not a compile
error, and it's not a runtime error either - the query genuinely succeeds
against the database.

**Fix:** never derive the SQL-string form from a parsed `syn::Ident`.
Keep the clean (never-`r#`-prefixed) `String` from the attribute as the
single source of truth for anything spliced as a SQL literal, and only
convert it to a `syn::Ident` (via `relations.rs`'s `parse_ident`, which
tries the plain form first and falls back to an `r#`-prefixed raw
identifier for a keyword) at the point something needs to be a genuine
Rust field-access expression. The two roles must come from independently
tracked values, not one value converted back and forth. Covered by a real
SQLite integration test using a `type`-named column on both sides of a
relationship (`crates/larust-macros/tests/model_relations.rs`'s
`Kind`/`Widget` structs) - a unit test on the generated *tokens* wouldn't
have caught this, since the bug was only observable as a wrong query
result against a real database, not as a compile error or an obviously
malformed SQL string.

## A crate can compile by accident via Cargo feature unification from a *dev*-dependency - `cargo check -p` alone won't catch it

**Symptom:** `#[derive(Debug)]` on a struct containing a `syn` type
(`syn::Path`, used in a couple of this workspace's proc-macro-internal
test helper structs) compiles fine under `cargo test -p larust-macros`,
but fails under a plain `cargo check -p larust-macros` with `` the trait
`Debug` is not implemented for `syn::Path` `` - the exact same source
code, two different outcomes depending on which command builds it.

**Why:** `syn`'s `Debug`/`Eq`/etc. impls for its own types are gated
behind its `extra-traits` feature, which `larust-macros`' own `[dependencies]`
declaration never requested (`features = ["full"]` only). But
`larust-macros`' `[dev-dependencies]` includes `sqlx` (used in its own
integration tests), and *some* transitive dependency reachable through it
(confirmed via `cargo tree -e features -i syn` - not `sqlx-macros` itself,
which only requests `["full", "derive", "parsing", "printing",
"clone-impls"]`, but something deeper in the chain, e.g. `synstructure` or
one of the `tracing`/`icu` proc-macro crates) *does* depend on `syn` with
`extra-traits` enabled - and Cargo unifies a crate's feature set across
every consumer built together in one invocation. `cargo test -p
larust-macros` builds test targets, which pulls in dev-dependencies, which
pulls in that chain, which unifies `extra-traits` into `syn` for the
*whole* crate (including the lib target) almost as a side effect. `cargo
check -p larust-macros` (lib-only, no test targets, no dev-dependencies
needed) never sees that unification, so it fails. `cargo build
--workspace`/`cargo test --workspace` also happen to pass, since some
other workspace member (`examples/blog`, via `sqlx`) pulls in the same
transitive `extra-traits` requirement regardless. (If you go looking for
the exact culprit yourself, don't assume it's `sqlx-macros` directly -
verify with `cargo tree`, since the actual source is one level further
down and shifts as dependencies get updated.)

**Why this is worth catching, not shrugging off as "well, the tests
pass":** the code only worked by accident - relying on a dev-dependency's
transitive feature request to make the crate's own *library* code compile
is fragile in a way that's easy to lose track of (drop the dev-dependency
that happened to be carrying the feature, or extract the crate for reuse
elsewhere without its test suite, and it silently stops compiling with a
confusing error at a location that looks unrelated to the actual cause).

**Fix:** declare the feature explicitly on the crate that actually needs
it - `larust-macros`' own `Cargo.toml` now requests `syn`'s `extra-traits`
directly (`features = ["full", "extra-traits"]`), rather than depending on
incidental unification from `sqlx`/`sqlx-macros`. General lesson: if
`cargo test -p <crate>` passes but you haven't separately confirmed `cargo
check -p <crate>` (or `cargo build -p <crate>`, lib-target-only) also
passes, a dependency this fragile can hide for a long time - worth an
occasional standalone check on a crate whose dev-dependencies are much
heavier than its normal dependencies, which is exactly `larust-macros`'
shape (all its `sqlx`/`axum`/`tokio` usage is dev-only, for its own
integration tests).

## `clippy::duplicated_attributes` flags a legitimately-repeated derive-helper attribute as a mistake - but only when they happen to share an argument value

**Symptom:** a struct with the *same* repeatable attribute applied twice
with different arguments - e.g. `#[belongs_to_many(Tag, ...)]` and
`#[belongs_to_many(Board, ...)]` on one `Post` struct, both entirely valid
and independently meaningful - fails `cargo clippy -- -D warnings` with
`duplicated attribute`, pointing at the second occurrence as if it were an
accidental copy-paste of the first.

**Why (confirmed empirically, not just inferred from the lint's name):**
it is *not* simply "the attribute path repeated" - two
`#[belongs_to_many(...)]` attributes with every argument genuinely
different from each other, including `foreign_key`, don't trigger it.
What actually triggers it is two invocations of the same repeatable
attribute sharing an *identical argument value* - in the case that hit
this, both attributes happened to specify `foreign_key = "post_id"`
(correctly - `Post`'s own foreign key column is legitimately the same
string in both of its pivot tables, since it's naming the same struct's
side of two different pivot relationships). Changing just that one shared
value to something else made the warning disappear even with the
attribute path still repeated twice. Confirmed by direct experiment: this
is a real, testable trigger condition, not the "any repeated path" theory
the lint's own name suggests - don't assume this is checking what its name
implies.

**Fix:** `#[allow(clippy::duplicated_attributes)]` on the struct, with a
comment explaining why (see `crates/larust-macros/tests/
model_belongs_to_many.rs`'s `Post` struct). This is necessarily a
whole-struct suppression, not scoped to just the coincidentally-shared
value - be aware that it also silences the lint for a *genuinely*
duplicated attribute added to the same struct later (e.g. a real
copy-paste mistake), so don't treat its presence as proof every attribute
on that struct is intentional; re-check by eye if you add another one.

## Regenerating `examples/blog` requires a two-step workspace-membership dance

The root `Cargo.toml`'s `members = ["crates/*", "examples/*"]` glob fails
outright (`failed to load manifest for workspace member` /
`os error 3`/`123`) if `examples/*` matches **zero** directories - which is
exactly the state right after `rm -rf examples/blog` and before `xr new`
recreates it. The standard fix used throughout this project's own history
(see any of the M0–M6 commits/sessions that regenerated the reference app):
temporarily narrow `members` to `["crates/*"]`, run `xr new examples/blog`,
then restore the `examples/*` glob. On Windows, also make sure your
shell's *own* working directory isn't inside `examples/blog` when you `rm
-rf` it - a directory can't be removed while a process (including your
own shell) has it as its cwd, and the resulting "device or resource busy"
error looks unrelated to that cause.

**This procedure is for a genuine full scaffold refresh - not for adding
one small change.** Confirmed the hard way while building the Scheduler
feature: `examples/blog` isn't just scaffold output frozen in time, it has
substantial hand-written customization layered on top across many prior
milestones (a full auth controller, `PostPolicy`, custom jobs/mail/events,
blog-specific tests) that the bare `xr new` template does not reproduce.
Running this regenerate procedure just to add a new `schedule:work`
branch wiped all of that back to a generic scaffold - 29 files changed,
575 deletions, caught immediately via `git diff --stat` and fully
recovered via `git checkout -- examples/blog` (the pre-regeneration state
was safely committed, so nothing was actually lost) plus deleting the
newly-created untracked scaffold files. **For a small, additive change to
an already-customized example app, hand-edit it directly (the same way
you'd edit `demo/src/main.rs`) - only reach for the regenerate-from-
scaffold dance when the actual goal is refreshing the whole app from the
current template**, immediately followed by manually re-applying whatever
customization it's supposed to still have.

## A session cookie's `Secure` attribute is silently dropped on any hostname browsers don't recognize as loopback - breaking CSRF with no error anywhere

**Symptom:** every state-changing request (register, login, any `@csrf`
form) fails with `419 CSRF token mismatch`, even though the exact same
flow works fine over `curl` and even though the page visibly has a
`_csrf_token` field filled in. No error, warning, or log line points at
the actual cause - from the server's point of view, it just received a
session with no stored token, which is indistinguishable from a stale or
forged submission.

**Why:** `tower-sessions` defaults the session cookie to the `Secure`
attribute (`crates/larust-http/src/session.rs`), which is correct and
should stay on by default - but browsers only treat a small allowlist as
a "secure context" over plain HTTP: loopback IP literals (`127.0.0.1`,
`::1`) and the literal hostname `localhost`. A custom local-dev hostname
- e.g. a `.test` domain added to `/etc/hosts` (the Laravel Valet
convention this project's own target audience is likely to reach for),
even one that resolves to `127.0.0.1` - is **not** on that allowlist. The
browser accepts the TCP connection fine (it really does resolve to
loopback) but silently discards any `Set-Cookie` response carrying
`Secure` for that hostname. The page still renders with a real CSRF token
embedded (`csrf::token()` returns the generated value regardless of
whether the session store write/cookie ever reaches the client), but the
next request carries no session cookie at all, so the server allocates a
brand-new empty session and compares the submitted token against a token
that was never set - a guaranteed mismatch, every time, on the very first
form submission.

**Fix:** `Config::session_secure_cookie` (`SESSION_SECURE_COOKIE` env var,
default `true`) threads through to `Router::with_sessions(secure: bool)` →
`default_session_layer(secure)` → `SessionManagerLayer::with_secure(..)`.
Set `SESSION_SECURE_COOKIE=false` in `.env` for local dev on a custom
hostname. Scaffolded apps ship the var (defaulted to `true`) with a
comment explaining when to flip it, specifically so this doesn't have to
be rediscovered by hitting the symptom above.

## `xr dev`'s file watcher must exclude the dev SQLite database, or the server rebuild-loops itself

**Symptom:** the server keeps rebuilding and restarting on its own, with
no code changes - worse, it tends to correlate with real traffic (a
`POST` request always seems to trigger it).

**Why:** `xr dev` (`crates/larust-cli/src/dev.rs`) watches the whole app
root recursively for the rebuild-and-restart loop. SQLite writes to its
database file in place (plus `-wal`/`-shm` journal files alongside it) -
if that file isn't excluded from the watch set, every write the app
itself makes to its own database (i.e. almost any `POST`/`PUT`/`DELETE`
handler) looks exactly like a source-code change to the watcher, which
rebuilds and restarts the server it's currently handling that very
request through. A self-inflicted feedback loop, not a flaky watcher.

**Fix:** `is_relevant()` in `dev.rs` explicitly excludes `target/`,
`.git/`, `storage/`, and anything under `database/` whose filename
contains `.sqlite` (covering the main file and its `-wal`/`-shm`
siblings) before a change is considered rebuild-worthy. If you add
another data directory outside `database/` to a generated app later
(e.g. a different DB engine's own file-based storage), extend this list
too - it isn't automatic.

## `cargo run`'s child process isn't reliably killed by killing `cargo run` itself

**Symptom:** after stopping/restarting a supervisor process that itself
launched the app via `cargo run`, the actual server binary is still
running and still holding the port - a second `cargo run` then fails
with `AddrInUse`, with no obviously-still-running `cargo run` process
visible to explain why.

**Why:** `cargo run` spawns the compiled binary as *its own* child
process and doesn't reliably forward signals or guarantee it dies when
`cargo run` itself is killed - there's no cross-platform guarantee the
grandchild goes down with the parent, only that `cargo run`'s *own*
process does. This is exactly the class of stray-process problem hit
firsthand earlier in this project's own development (needing manual
`taskkill //F //IM <name>.exe` after backgrounding a `cargo run`).

**Fix:** `xr dev` (`crates/larust-cli/src/dev.rs`) never spawns `cargo
run` as its watched/killed child at all. It runs `cargo build
--message-format=json-render-diagnostics` to completion first (a
short-lived process, no orphan risk), parses the JSON stream for the
`compiler-artifact` message's `executable` path, and spawns *that binary
directly* as the tracked `Child`. `Child::kill()` on a directly-spawned
process is reliable and already cross-platform in `std` - no `taskkill`
shelling needed there, specifically *because* the handle being killed is
the real server process, not a build-tool wrapper around it.

## On Windows, `cargo build` cannot overwrite a running binary's own `.exe` file

**Symptom:** `xr dev`'s rebuild fails with `error: failed to remove file
...\target\debug\<name>.exe / Access is denied (os error 5)` - every
time, on every second-and-later rebuild, even though the source change
itself is completely valid and would compile fine on its own. Confirmed
empirically while building this feature: the very first `xr dev` build
succeeds (no old process yet), and the very next one - triggered by an
otherwise-trivial one-line edit - fails with exactly this error.

**Why:** unlike Unix (where you can unlink/replace a running process's
executable file freely; the running process keeps using the old inode
until it exits), Windows keeps a still-running `.exe` file locked against
being overwritten or deleted.

**First (superseded) fix:** kill the previous child *before* calling
`cargo build`, not after. This worked around the lock but reintroduced a
real, user-visible outage window on every save - the whole site was
unreachable for the entire rebuild, not just an instant swap - which
defeats the point of a dev-reload loop. Confirmed as a real UX regression
by live-testing `xr dev`, not just reasoned about in the abstract.

**Real fix:** stop ever spawning the running server directly from the
file `cargo build`'s linker writes to (`target/debug/<name>.exe`) at all.
`rebuild_and_restart()` now copies every successful build to a fresh,
monotonically-increasing release slot (`storage/releases/dev-1.exe`,
`dev-2.exe`, …, via `release_slots.rs`) and spawns from *that* copy
instead - reusing the exact `storage/releases/current` pointer convention
`lifecycle::handoff::resolve_binary_path` already established for
production deploys (see "Zero-downtime deploys" in
`docs/ARCHITECTURE.md`). Since nothing ever holds `target/debug/<name>.exe`
itself open, the *next* build's linker is always free to overwrite it,
regardless of whether the previous server is still running. The old
process keeps serving for the *entire* duration of every later build -
including a build that fails outright, which now leaves the last
known-good server up rather than taking the whole site down - and is only
asked to hand off, via the admin channel's `RESTART`/`STOP` commands
(`lifecycle::admin`, auto-enabled under `LARUST_DEV_RELOAD` with no
app-level opt-in), once the new build is already copied and ready. Slots
are never reused across generations - a 2-slot rotation was considered
and rejected, since overwriting slot A for generation 3 requires
generation 1 (which ran from slot A) to have actually finished exiting,
which is only *eventually* true, not guaranteed by the time a fast
incremental rebuild completes.

## The same Windows "Access is denied" can still happen with the `release_slots` fix in place - something *outside* `xr`'s own process tree, not a regression

**Symptom:** reported directly, on a real machine, well after the
`release_slots`-copy fix above had already shipped: `xr dev`'s rebuild on
a change still failed with the identical `error: failed to remove file
...\target\debug\<name>.exe` / `Access is denied. (os error 5)`, and
separately, `xr upgrade` failed with `error: failed to move
...\.cargo\bin\cargo-install<random>\xr.exe to ...\.cargo\bin\xr.exe` /
the same `Access is denied. (os error 5)`.

**Why this isn't the bug above, recurring:** that fix guarantees the
*running server* never holds `target/debug/<name>.exe` open (it runs
from a `storage/releases/dev-N.exe` copy instead) - and `xr upgrade`'s
own pre-check (`process_scan::other_running_xr_pids`, via `tasklist /FI
"IMAGENAME eq xr.exe"`) found zero other `xr` processes running either
time, ruling out another tracked `xr` invocation as the culprit too. Both
times, something entirely outside `xr`'s own process tree briefly held
the freshly-written `.exe` open instead - almost certainly Windows
Defender (or another antivirus/EDR product) doing a real-time scan of a
just-linked binary, which neither command can detect or wait on
proactively before the fact, only react to after it fails.

**Fix (two layers, same reasoning, two different commands):**

1. **Retry automatically, narrowly.** Both `dev.rs::build()` (wrapping
   `build_once`) and `upgrade.rs::run_cargo_install()` now retry the
   *whole* failed command - 5 attempts, 400ms apart - but only when the
   captured failure text matches
   `process_scan::looks_like_a_transient_windows_file_lock()` (the
   specific verb + Windows error code, not "Access is denied" alone,
   which could just as easily be a genuine, persistent permissions
   problem a retry would never fix). Retrying the whole command, not
   just the failed removal/move (cargo owns that step internally -
   there's nothing smaller to retry), is cheaper than it sounds: for `xr
   dev`, cargo's own incremental cache means only the one failed link
   step actually redoes any work; for `xr upgrade`, the crate is already
   built from the previous attempt in cargo's own registry cache. In the
   common case (a scan clearing in well under a second) this makes the
   whole failure invisible.
2. **Remove the cause, on request.** `xr upgrade --fix` is reached only
   once that retry budget is already exhausted and the failure still
   matches the same signature - at that point another retry clearly
   isn't enough on its own. It runs `Add-MpPreference -ExclusionPath
   '<cargo bin dir>'` (resolved via `CARGO_HOME`, falling back to
   `%USERPROFILE%\.cargo` - confirmed directly from a real reported path,
   `cargo install` stages its temporary build output *inside*
   `.cargo\bin\cargo-install<random>\` before moving the final binary up
   one level, so excluding that one directory covers both halves of the
   failure), then retries once more. `Add-MpPreference` itself enforces
   the Administrator-elevation requirement; there's no reliable way to
   check that beforehand from a plain `Command` call, so this just
   attempts the real operation and, on failure, prints the exact command
   to run from an elevated shell instead of guessing first. Deliberately
   not automatic/unconditional - modifying a security product's
   configuration is a meaningfully bigger step than retrying a file
   operation, and a machine that never hits this at all has no business
   having it done on its behalf. `xr dev` has no `--fix` equivalent yet -
   its own rebuild loop writes to whatever project's `target/` a
   developer happens to be in, not one fixed, well-known directory the
   way `.cargo\bin` is for every `cargo install` on a machine, so the
   same one-shot exclusion doesn't generalize there as cleanly.

**A genuine bootstrap trap, reported directly: none of the above helps
if the *installed* `xr` predates it.** `xr upgrade` failing outright -
no retry happening, no mention of `--fix` anywhere in the output, just
the bare `cargo install failed - see the output above` - can mean
exactly what it looks like: whichever `xr` is actually running the
command was built from a commit before this retry/`--fix` logic
existed (`xr --version` shows the commit; compare against this repo's
own log), so the binary doing the upgrading has no way to apply a fix
it doesn't contain yet. `xr upgrade` can't fix itself out from under
itself here - there's no code in an old binary that can retroactively
retry smarter. The escape hatch is to go around `xr upgrade` entirely,
once: run `cargo install larust-cli --force` directly (the same command
`xr upgrade` would have run internally, just without the wrapper), and
if it hits the identical "Access is denied," apply the `Add-MpPreference`
exclusion by hand first, from an elevated shell, exactly as `--fix`
would have. Once that one plain install succeeds, the newly-installed
`xr` has the real retry/`--fix` logic built in, and every `xr upgrade`
after that is self-healing again - this is a one-time bootstrap gap,
not a recurring design flaw.

## `xr upgrade` can never succeed at all on Windows, even on an already-current `xr` - a different, deeper bug than the bootstrap trap above

**Symptom:** reported directly, immediately after bootstrapping past the
trap above with a fresh, fully up-to-date `xr`: running `xr upgrade
--force` again (specifically to check whether upgrading would work *next*
time) failed with the identical `error: failed to move
...\.cargo\bin\cargo-install<random>\xr.exe to ...\.cargo\bin\xr.exe` /
`Access is denied. (os error 5)` - proving this was never actually a
transient-lock problem for this particular command at all, since neither
the 5x retry nor `--fix`'s Defender exclusion could have cleared a lock
that was never going away in the first place.

**Root cause, user's own hypothesis, confirmed directly via research into
other projects hitting the identical failure in their own self-update
code:** Windows allows *renaming* a running executable's backing file,
but never *overwriting* one in place. `xr upgrade`'s own process is
*always* the exact file `cargo install` needs to replace - there's no
version of running `xr upgrade` that doesn't involve `xr.exe` staying
alive as cargo's own parent process for the whole install - so this
failure was never intermittent for this specific command the way an
antivirus scan is; it was 100% deterministic, on every machine, every
time, for as long as `xr upgrade` has existed. The reason the earlier
bootstrap fix (running `cargo install larust-cli --force` *directly*,
not via `xr upgrade`) worked: `cargo.exe`, not `xr.exe`, was the parent
process there, so nothing was holding the destination file open at all.

**Fix:** `xr upgrade` now renames its own running `xr.exe` aside (to
`xr.exe.old`) *before* ever invoking `cargo install`, whenever the
install destination resolves (via canonicalized paths, not raw string
comparison - a drive-letter-case or `\\?\`-prefix mismatch could
otherwise miss a real match, or worse, misfire on an unrelated file) to
the exact file this process is currently running from. That frees the
destination path, so `cargo install`'s own move succeeds completely
normally - the fix lives entirely on the `xr upgrade` side; nothing
about `cargo install` itself changes or needs to. On success, the
leftover `.old` file is removed (best-effort - harmless clutter, not
worth failing an otherwise-successful upgrade over if it can't be). If
`cargo install` still fails for some *other* reason after the path was
freed, the original `xr.exe` is restored immediately, before the error
is ever returned - the destination is guaranteed still vacant at that
point (cargo never got far enough to write there, which is exactly what
the failure means), so this restore is expected to always succeed; if it
somehow doesn't, that's surfaced as its own loud, explicit error rather
than silently leaving the user without a working `xr` at all. This is
orthogonal to, and sits *before*, the existing retry/`--fix` logic above
- that logic still exists and still matters for genuinely transient
locks (an antivirus scan during the build itself), just not for this
specific, permanent, self-inflicted one.

Only ever relevant on Windows - confirmed, not assumed: Unix's true
unlink-then-create semantics mean a running process keeps its own
now-unlinked file handle perfectly happily no matter what a sibling
process later creates at that same path, which is exactly why this
exact command already works fine, unmodified, on every Linux/macOS CI
run this project already does.

## `APP_DEBUG=true` in production leaks full error detail to any client

**Symptom:** not a bug exactly - a real security exposure if this gets
deployed by mistake. With `APP_DEBUG=true`, every `AppError::Internal`/
`Config` renders an HTML page containing the raw error message and its
full `source()` chain - which, for the errors this framework actually
produces, routinely includes real SQL text, sqlx driver error strings
(potentially schema/column names), and file paths from `Config`-loading
failures. Every caught panic renders the panic payload *and*, if
`RUST_BACKTRACE` is set (as `xr dev --debug` sets it automatically), the
real captured stack trace - full source file paths and function names
for every frame, including any third-party dependency's internal layout.

**Why:** this is the intended, documented behavior of debug mode - see
`docs/ARCHITECTURE.md`'s "Descriptive errors" section - not a defect.
`Config::app_debug` defaults to `false` specifically so an unconfigured
deployment is safe, but `xr new` scaffolds `APP_DEBUG=true` into the
generated app's own `.env` (matching Laravel's own scaffold, which does
the same for local-dev convenience) - meaning the unsafe value is the one
that ships by default in every generated project's checked-in-by-default
`.env` file, unless a developer remembers to flip it before deploying.

**Fix:** never enable `APP_DEBUG` outside local development. Set
`APP_DEBUG=false` (or unset the var, and don't hardcode `true` into
`config/app.rs`'s own `env_bool("APP_DEBUG", ...)` default) in any real
deployment's environment.

## Sessions used to be backed by an in-memory store, wiped on every process restart

**Symptom (if you're reading this from an old build/branch):** every
logged-in user gets silently logged out on every restart - including
`xr dev`'s rebuild-and-restart-on-save cycle, so this was hit constantly
during ordinary local development, not just on real deploys.

**Why:** `larust_http::session::default_session_layer` used to build a
`tower_sessions::MemoryStore` - data lived only in that one process's
memory, gone the moment the process exited, for any reason. This was a
known, documented gap from the start (the original doc comment already
said a persistent store was "a natural later addition"), not something
that snuck in unnoticed.

**Fix:** `larust_http::session` now builds a `SqliteStore` (from
`tower-sessions-sqlx-store`) over the app's own connection pool instead -
see `docs/ARCHITECTURE.md`'s "Sessions" section. `Router::with_sessions`
now requires a `&SqlitePool` and is `async`; there's no in-memory option
left in the public API to accidentally reach for. If you're reading this
gotcha because you're on an old build that still has the symptom, update
past the commit that added this section.

## Raw `WSASocketW` fails with "the application has not called WSAStartup" unless something else already has

**Symptom:** `lifecycle::listener::windows::inherit` (part of the
zero-downtime restart handoff - see `docs/ARCHITECTURE.md`'s "Zero-downtime
deploys" section) panicked with `Os { code: 10093, kind: Uncategorized,
message: "Either the application has not called WSAStartup, or WSAStartup
failed." }` the first time a spawned handoff-replacement process tried to
reconstruct its inherited listener via raw `WSASocketW`. An earlier,
simpler throwaway spike proving the same `WSADuplicateSocketW`/`WSASocketW`
mechanism worked fine - the difference turned out to matter.

**Why:** Rust's `std::net` lazily calls `WSAStartup` on first use, on
Windows - but only when something actually calls into `std::net`. The
spike's own `parent`/`child` binaries both called `std::net::TcpListener::
bind` before ever reaching the raw Winsock calls, triggering that lazy
init as a side effect without either binary knowing it. A real
handoff-replacement process, though, does nothing with `std::net` before
reconstructing its *inherited* listener via raw `WSASocketW` - there's
nothing to trigger the lazy init at all, so the very first Winsock call in
that process's lifetime is the one that needs it already done.

**Fix:** `lifecycle::listener::windows`'s `prepare_for_handoff` and
`inherit` both call an explicit `ensure_wsa_started()` (a bare `WSAStartup`
call) as their first line - safe to call repeatedly per-process (each call
just increments an internal reference count; nothing here ever calls the
matching `WSACleanup`, which is fine for a process that will simply exit
eventually).

## `tokio::signal::ctrl_c()` on Windows never resolves on `CTRL_BREAK_EVENT` - only real `CTRL_C_EVENT`

**Symptom:** a real, separate controlling process (a test harness spawning
a child and trying to signal it; in production, one process asking another
to shut down) sends `GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, child_pid)`
to a specific child process - and the child is simply killed outright by
Windows' own default handler (exit code `3221225786` /
`STATUS_CONTROL_C_EXIT`), never reaching any of its own async signal
handling at all, even though `tokio::signal::ctrl_c()` is awaited right at
the top of its `main()`.

**Why:** `GenerateConsoleCtrlEvent` cannot target `CTRL_C_EVENT` at one
specific process - the API only accepts `dwProcessGroupId = 0` for that
event, which broadcasts to *every* process sharing the sender's own
console, including the sender itself. `CTRL_BREAK_EVENT` is the one
console-control event that genuinely can target a single, specific process
group (the target must be spawned with `CREATE_NEW_PROCESS_GROUP` for
this) - so it's the only practical choice for "ask this one process,
specifically, to stop." But `tokio::signal::ctrl_c()` only ever resolves
on a real `CTRL_C_EVENT`; a `CTRL_BREAK_EVENT` with no application handler
registered for it falls straight through to the OS's own default handler,
which terminates the process immediately, skipping graceful shutdown
entirely. Confirmed by building a minimal two-binary reproduction and
watching it fail exactly this way before the fix - not assumed from
documentation.

**Fix:** `lifecycle::signal::wait_for_termination` also listens on
`tokio::signal::windows::ctrl_break()` (`#[cfg(windows)]`), alongside
`ctrl_c()` and (`#[cfg(unix)]`) SIGTERM, combined via `tokio::select!`.
Any of the three now triggers graceful shutdown correctly.

## `socket2::Socket` has no `set_cloexec` setter - caught only by cross-compile type-checking, not by running the code

**Symptom:** `E0599: no method named 'set_cloexec' found for struct
'Socket'` - but only visible via `cargo check --target
x86_64-unknown-linux-gnu`, since the dev machine this feature was built on
is Windows and the `#[cfg(unix)]`-gated file this lived in
(`lifecycle::listener::unix`) is never even compiled there natively.

**Why:** `socket2` was assumed (not verified against its real API before
writing the code) to expose the same `set_cloexec(bool)` setter its
`cloexec()` getter's name would suggest - clearing `FD_CLOEXEC` on a
duplicated listener fd is exactly what's needed before handing it to a
spawned child (Rust's std sets `FD_CLOEXEC` on every socket by default,
specifically to *prevent* fd inheritance across `exec`, which this feature
needs to deliberately undo for one specific duplicated fd). No such setter
exists on `Socket` in the version this workspace resolved.

**Fix:** dropped the `socket2` dependency entirely for this and used a
direct `libc::fcntl(fd, F_GETFD)` / `libc::fcntl(fd, F_SETFD, flags &
!FD_CLOEXEC)` pair instead - the standard, well-known way to clear
`FD_CLOEXEC` on Unix, with no dependency on `socket2`'s API surface
matching an assumption at all. Broader lesson this reinforces (see also
"a crate can compile by accident via Cargo feature unification" elsewhere
in this file): **cross-compile type-checking a `#[cfg(unix)]`-only file
from a Windows dev machine is not optional** for this codebase going
forward - `cargo check -p larust-core --target x86_64-unknown-linux-gnu
--tests --bins` (target added once via `rustup target add
x86_64-unknown-linux-gnu`) catches real API-shape mistakes in
platform-gated code that would otherwise ship completely unverified.

## Unix fd inheritance is fixed at `fork()` time - preparing a duplicate fd *after* `Command::spawn()` can never reach that child at all

**Symptom:** every real restart-handoff replacement on Linux aborted
instantly with `fatal runtime error: IO Safety violation: owned file
descriptor already closed, aborting` - not occasionally, every single
attempt, confirmed 100% reproducible both under WSL2 and (per the CI logs
that first surfaced it) real `ubuntu-latest` GitHub Actions runners. The
CI log's own timing data ruled out the initial guess (a slow CI machine
missing the 15s `HANDOFF_READY_TIMEOUT`): three retried attempts plus
their between-attempt delays finished in 1.45s total, which is physically
impossible if any single attempt had actually waited out a 15-second
timeout - meaning every attempt was failing *fast*, not slow.

**Why:** `lifecycle::handoff::spawn_replacement_and_wait_for_ready` called
`command.spawn()` (forking the child) *before* calling
`listener::prepare_for_handoff()` (which duplicates the listener socket
and clears its `FD_CLOEXEC` flag) - the order Windows genuinely requires,
since `WSADuplicateSocketW` needs the child's real PID, which only exists
after spawn returns. But POSIX `fork()` copies the parent's fd table as a
point-in-time snapshot the instant it happens; a fd created and
CLOEXEC-cleared *afterward* can never retroactively become part of an
already-forked child's own fd table. The child ended up reconstructing a
`TcpListener` from a fd number the OS had simply never granted it - the
first real syscall touching it (`std_listener.try_clone()`, itself just
building the admin-channel's own independent handle) revealed the fd was
never open, and Rust's debug-mode io-safety check aborts the process
rather than silently letting a stale fd number get reused for something
else. Confirmed directly, not assumed: adding temporary `/proc/self/fd`
diagnostics on real WSL2 Linux showed the exact same baseline fd table
before and after `inherit()` ran - the "inherited" fd never actually
existed in the child at any point. `lifecycle::listener::unix::
prepare_for_handoff`'s own doc comment had already stated the correct
requirement ("Must run before the child is spawned") - the calling code
in `handoff.rs` just didn't follow its own documented contract.

This also explains why it went unnoticed for so long despite the
neighboring "`socket2::Socket` has no `set_cloexec` setter" gotcha above
already establishing that cross-compile type-checking from Windows was
this codebase's only prior verification of this file: type-checking
proves the code compiles, never that fork-time semantics are respected -
that's a runtime property only actually *running* the code on real Linux
can catch. WSL2, invoked directly from a Windows-hosted session (`wsl.exe
-e bash -c "..."`, no separate install needed - it mounts the host's
drives and shares its own real Linux kernel), was what finally closed
that gap and made this reproducible on demand outside CI.

**Fix:** on Unix, `prepare_for_handoff` (called with a dummy pid, which
the Unix implementation has always ignored) now runs *before*
`command.spawn()`; Windows keeps the original after-spawn order,
unchanged. This process's own copy of the pre-spawn duplicate is
explicitly closed (`listener::close_duplicated_fd`) once spawn returns
(success or failure) - otherwise every restart attempt would leak one fd
for the rest of the process's life, since `into_raw_fd()` deliberately
hands off Rust-level ownership entirely and nothing else was ever closing
it. `tests/listener_handoff.rs` had independently reproduced the same
"spawn before prepare" mistake in its own test-local code (it drives the
low-level functions directly, bypassing `handoff.rs`'s orchestration
entirely) and needed the identical reordering.

**Follow-up bug this fix surfaced:** with the ordering fixed, real CI on
Linux immediately found a second, related gap: `spawn_replacement_and_
wait_for_ready` could return a hard `Err(BrokenPipe)` - not its own
documented `Ok(None)` for "this replacement isn't viable" - when a
replacement crashed fast enough to have already exited (closing its own
stdin) before the parent finished writing the listener encoding to it.
Ironically caught by the exact test built to prove graceful handling of
a crashing replacement, `handoff.rs`'s own "a replacement that crashes
immediately is reported as not ready" - the stdin write itself used a
bare `?`, propagating the write failure instead of treating it the same
way every other non-viable-replacement path already does. Fixed by
wrapping the write, logging via `tracing::warn!`, killing/reaping the
already-dead child, and returning `Ok(None)` on failure there too.
Verified with 15 repeated real runs on WSL2 Linux, zero recurrences.

## `PR_SET_PDEATHSIG` fires on *any* parent exit, including the normal, successful end of the very handoff it's meant to protect

**Symptom:** real CI on `ubuntu-latest` found a far more severe regression
than either fd-inheritance bug above: `zero_downtime_restart.rs` reported
`traffic summary: 845 succeeded, 149 needed exactly one retry, 149 failed
even after a retry` - a sustained rate of genuine `ConnectionRefused`
failures (roughly 45-47/second, confirmed by comparing a 3-second run
against a 9-second run at the same rate) for as long as traffic kept
flowing after a handoff, not a brief blip at the transition moment.
Reproduced identically on real CI hardware and on WSL2.

**Why (the long way there):** four separate hypotheses were tried and
disproven before finding the real cause, in order: (1) the listen
backlog (128 default) - increasing it 8x via `socket2` had zero effect;
(2) client-side ephemeral port exhaustion - a standalone script hammering
a stable, never-restarted fixture showed zero failures, ruling out the
client; (3) the test's raw-`TcpStream` client specifically - swapping it
for a curl subprocess reproduced the identical failure count, proving any
client hitting a real restart sees this, not just this test's own code;
(4) the listener-sharing mechanism itself - a full `SO_REUSEPORT`-based
redesign (each process independently binding its own socket to the same
port, no shared fd at all) was built specifically to rule this in or out,
and showed the *exact same* "149" failure count as the original
fd-duplication design. Two structurally unrelated listener-sharing
mechanisms producing byte-for-byte identical failure counts is what
finally proved the bug lived somewhere else entirely.

Following the user's own suggestion to question the test harness itself:
disabling the restart command in the test entirely, keeping everything
else identical, produced 11389 requests with zero failures - proving the
harness was clean and the bug only manifests when a real handoff happens.
Disabling `supervisor::prepare`'s `PR_SET_PDEATHSIG` call (armed via a
`Command::pre_exec` hook at the time) eliminated the failures completely -
the actual breakthrough. The first fix attempted from there was wrong: a
theory that attaching any `pre_exec` closure forces `Command::spawn()`
onto a hazardous raw `fork()` path instead of `posix_spawn()`, dangerous
for a multi-threaded Tokio process. Moving the same `prctl` call to run
post-`exec` instead (inside the replacement's own already-execed
`Application::serve()`) did *not* fix it - identical 149 failures - which
disproved the fork-hazard theory outright.

The real cause: `PR_SET_PDEATHSIG` delivers its configured signal
whenever the parent dies **for any reason at all**, including a
completely normal, expected exit - and the predecessor in every
*successful* handoff does exactly that, deliberately, the moment its own
drain completes. The brand-new replacement, having armed pdeathsig
against that exact predecessor, receives an unwanted `SIGTERM` the
instant its predecessor exits successfully, and its own
`wait_for_termination()` graceful-shutdown handler - correctly, given
what it was told, but wrongly given the actual situation - treats this as
a real shutdown request and starts draining, even though it's supposed to
be the new long-lived primary server.

**Fix:** kept `PR_SET_PDEATHSIG`, but scoped its lifetime correctly:
`lifecycle::supervisor::arm_pdeathsig()` is called as early as possible
inside a replacement's own `Application::serve()` (protecting the real
case this exists for - the predecessor crashing *before* the handoff
completes), and `disarm_pdeathsig()` is called immediately after
`readiness::announce_ready()`, before the replacement starts accepting
connections. From that point on, the predecessor's own exit is
deliberately no longer something to react to. Confirmed fixed: 5
consecutive end-to-end runs on WSL2 all passed cleanly (11267, 11162,
11162, 11056, 11096 succeeded; zero double-failures), plus a clean full
single-threaded suite run and clean CI.

**Why `SO_REUSEPORT` was reverted rather than kept:** since it was
disproven as the cause of the bug above, and the original fd-duplication
design already worked correctly once pdeathsig was fixed, `SO_REUSEPORT`
was providing no benefit - while it introduced a distinct, genuine
problem of its own (the well-known "hitless restart" issue): each process
gets its *own* independent accept queue under `SO_REUSEPORT`, with the
kernel load-balancing new connections between every socket bound to that
port by its own hash, so any *other* socket bound to the same port -
including a bare, never-serviced `TcpListener`, exactly what
`handoff.rs`'s own tests hold as their `parent_listener` - silently steals
a fraction of traffic forever, with no error raised anywhere. This
surfaced as real, intermittent `Os { code: 11, kind: WouldBlock }`
failures in `handoff.rs`'s own tests once `SO_REUSEPORT` was in place.
Reverted back to the original fd-duplication mechanism (`lifecycle::
listener::unix::prepare_for_handoff`/`inherit`), which has no such
ambiguity - there is only ever one shared accept queue, so whichever
process actually calls `accept()` gets the connection regardless of how
many fds reference that socket. The listen-backlog increase (`socket2`-
based `bind()`, `LISTEN_BACKLOG = 1024`) was kept independently - a real,
safe improvement on its own merits, even though it was disproven as this
bug's cause.

## Windows named pipes: creating a second exclusive instance while another process still holds one alive fails with `ERROR_ACCESS_DENIED`

**Symptom:** during a restart handoff (`docs/ARCHITECTURE.md`'s
"Zero-downtime deploys"), the *replacement* process's own admin-channel
loop panicked immediately on startup: `failed to create admin channel pipe
...: Access is denied. (os error 5)` - even though the replacement was the
very first thing to ever try creating *its own* pipe instance for that
name (`first_instance` was `true` in its own tracing).

**Why:** the replacement process starts its own admin-channel loop as
part of its own ordinary boot sequence, which runs concurrently with -
not strictly after - its predecessor's own shutdown sequence. The
predecessor's admin-channel task only releases its pipe instance once its
own `run_until_successful_handoff` call actually returns (right after it
finishes acknowledging the restart command and handing back the `Child`
handle) - a moment that isn't guaranteed to have already happened by the
time the brand-new replacement process reaches its own first
`ServerOptions::first_pipe_instance(true).create(...)` call. Two processes
very briefly both need the same exclusive pipe name during the handoff
window, which is exactly what `first_pipe_instance(true)` is designed to
forbid. Confirmed by adding temporary tracing and watching the exact
sequence: `connected` → `read line: RESTART` → replacement's `creating
pipe instance, first_instance=true` → panic, all within the same test run.

**Fix:** `lifecycle::admin::windows::create_pipe_instance` retries the
*first* instance's creation with a short delay (up to ~5s total) instead
of failing on the first attempt - by the time a real predecessor is
actually mid-shutdown, it releases its own instance well within that
window. Every instance *after* the first (once a process has established
itself as the sole owner) is created fresh, one at a time, only once the
previous connection has fully finished and been dropped - attempting to
hold two instances open *within the same process* also hits
`ERROR_ACCESS_DENIED`, a related but distinct constraint from the
cross-process race above.

## `Path::canonicalize()` on Windows produces a `\\?\`-prefixed path Cargo's manifest parser rejects

**Symptom:** writing `crates/larust-cli/tests/dev_e2e.rs` (the real
end-to-end test proving `xr dev`'s zero-downtime reload actually works -
see "Zero-downtime deploys" in `docs/ARCHITECTURE.md`), the test's own
`xr dev` subprocess failed every time with `error: failed to parse
manifest ... invalid path url \`//?/E:\vsprojects\RustLaravel\crates\
larust-core\``, even though the path being written into the fixture's
`Cargo.toml` was, by every normal appearance, just an ordinary absolute
path.

**Why:** the path had been produced via `.canonicalize()`, called
specifically to turn `CARGO_MANIFEST_DIR/../larust-core` into an absolute
path safe to embed in a `Cargo.toml` copied into an unrelated tempdir far
outside this repo's own directory tree. On Windows, `canonicalize()`
doesn't just resolve `..`/symlinks - it also prepends the verbatim/UNC
`\\?\` prefix (`\\?\E:\vsprojects\...`), which is a legitimate, well-formed
Windows path in general, but not one Cargo's own manifest-path parser
accepts as a dependency `path = "..."` value. Confirmed empirically by
running the test and reading the exact `cargo build` failure `xr dev`
itself surfaced, not assumed from documentation.

**Fix:** don't `.canonicalize()` at all - `CARGO_MANIFEST_DIR` is already
guaranteed absolute by Cargo itself, so a plain `Path::join("../larust-core")`
is both sufficient and portable, with no verbatim-path prefix to strip.
Broader lesson: `canonicalize()`'s output is not a safe drop-in replacement
for "an absolute path" specifically on Windows, whenever that output is
about to be written into a context (a manifest, a shell command, another
tool's config file) that wasn't written expecting a `\\?\`-prefixed
string.

## `xr convert`'s demo-scaffold cleanup was a real, silent coupling to `scaffold.rs`'s current output (fixed)

**What:** `xr convert` (`crates/larust-cli/src/convert.rs`) calls
`scaffold::new_app` to get a real, already-tested project skeleton, then
immediately deletes the files `remove_demo_scaffold` knows `new_app`
writes by default (a `PostController`, a `Post` model, one migration, one
form request, one integration test, and its demo Blade templates) and
resets three `mod.rs` files to empty, before layering the real converted
content on top. This is deliberate - see `docs/ARCHITECTURE.md`'s "Laravel
conversion" section.

**The trap (historical):** `remove_demo_scaffold` originally carried its
own separately hardcoded `to_remove`/`to_reset` arrays, duplicating (by
hand-transcription) the same paths `scaffold()` wrote to via inline string
literals at each `write_file` call site. Nothing compile-time-checked that
the two copies stayed in sync - if `scaffold.rs`'s demo scaffold ever
changed (a new demo file added, an existing one renamed, a new `mod.rs`
entry), the failure mode was silent and only showed up in a converted app:
either a stale demo file survived into every converted project alongside
the real converted controllers, or a `mod.rs` still referenced a file
`remove_demo_scaffold` deleted under the old name, breaking the build with
a confusing "file not found" error unrelated to the Laravel app actually
being converted.

**Fix:** `scaffold.rs` now names every demo-scaffold path as a constant
right next to the `write_file` call that produces it (e.g.
`POST_CONTROLLER_PATH`), and collects them into two `pub(crate)` arrays,
`DEMO_SCAFFOLD_FILES` (deleted outright) and `DEMO_SCAFFOLD_MOD_FILES`
(reset to empty) - both defined immediately above `fn scaffold(...)` so
they sit next to the writes they describe. `remove_demo_scaffold` now
iterates `scaffold::DEMO_SCAFFOLD_FILES`/`DEMO_SCAFFOLD_MOD_FILES`
directly instead of maintaining its own copy, so there's exactly one
source of truth - a change to one is automatically visible to the other, a
missing entry is a compile error (an unresolved path constant) rather than
a silent runtime gap. A new test,
`scaffold::tests::every_demo_scaffold_path_exists_after_a_real_scaffold`,
scaffolds a real app and asserts every path in both arrays exists
afterward, catching the remaining risk: someone adding a new demo
`write_file` call with an inline literal path and forgetting to also add
it to one of the two arrays. `routes/web.rs`'s special-case content reset
(below) is unaffected - it was never part of either array, since it's
reset to a real stub rather than deleted or blanked.

**Confirmed hit, not just theoretical (from before this fix):** wiring `routes/web.rs` into
`lib.rs` (`#[path = "../routes/mod.rs"] pub mod routes;`, part of
reactivating the `routes/{web,api,console}.rs` convention) broke exactly
this integration test. `remove_demo_scaffold` reset
`app/Http/Controllers/mod.rs` to empty as always, but `routes/web.rs`
(now actually compiled, unlike before this feature) still referenced the
just-deleted demo `PostController::create` - a `mod.rs` file can be reset
to `""` since nothing else needs to compile against it, but `routes/web.rs`
can't be, since `lib.rs` still declares it as a module and it must stay
valid Rust. Fixed by having `remove_demo_scaffold` overwrite
`routes/web.rs`'s *content* (not just resetting a `mod.rs` list entry)
with a trivial `Router::new()` - harmless because `write_main_rs` already
writes its own self-contained route chain straight into `main.rs` rather
than calling into `routes::web::routes()` (making the converter itself
route-file-aware is a separate future task).

## `@push`/`@stack` can't cross a `<wire:...>` mount, or a `.into_html()` string hand-off (fixed for initial render + live updates)

**Symptom (historical):** a `@push('head')` block sitting inside a
`<wire:...>`-mounted component's own content template (or inside a
"layout-wrap" page's content template, glued to its layout via `render()`'s
own `view!(...).into_html()` call) never reached a `@stack('head')` in the
surrounding layout - the pushed content (a shared SEO/meta-tag component's
`<title>`/OG tags, or a page's own extra `<link rel="stylesheet">` tags)
silently rendered as nothing, with no error anywhere.

**Why:** `@push`/`@stack` resolve once, statically, at `view!(...)` macro
expansion time, over whatever single tree that one macro invocation's own
`larust_view::resolve_with_context` call sees. A `<resource:...>` tag's
own named template *is* part of that same tree (its content is loaded and
`substitute_stacks`/`substitute_globals`-applied inside the same
`codegen_node` pass - see `Node::Resource`'s codegen arm in
`larust-macros/src/view.rs`), so `@push`/`@stack` split across a
`<resource:...>` boundary works fine. But `<wire:...>` is fundamentally
different: it's a *runtime* mount (`larust_live::mount`, reached via
`larust_support::wire::mount`), backed by session storage so the component
can be independently re-rendered later via `POST /__larust_wire/{id}`
without re-rendering the whole page - its `render()` is a wholly separate
`view!(...)` call with no shared AST at all. The exact same gap exists for
a "layout-wrap" page's own `render()` (`let content = view!("page",
{...}).into_html(); view!("layout", { slot: content, ... })`) - two
independent macro calls glued by a plain `String`, not one call's own
resolved tree.

**Fix, part 1 - initial render:** `larust_view::push_registry` is a small,
task-local, per-request runtime registry (mirroring the `POOL_OVERRIDE`/
`BACKEND_OVERRIDE` task-local shape in `larust-orm::pool`). Every `@push`
that goes unconsumed within its own tree now records into it (instead of
silently rendering as nothing), and a `@stack` with **no local pushes of
its own** (the common real shape - a layout's `@stack('head')` exists
purely to catch outside contributions) leaves a runtime drain marker
behind instead of just vanishing (see `substitute_stacks`'s own doc
comment in `larust-view/src/resolve.rs`). `larust_http::push_registry_scope`
wires a fresh scope around every request unconditionally (in
`Router::into_axum_router`, not an opt-in `.middleware(...)` the way CSRF
is) - an app forgetting to opt in would silently reintroduce the exact
failure this closes.

That alone isn't sufficient, though - found via a real test against this
demo app's own `posts/create.blade.xr` (`@extends('layouts.app')`, one
shared tree with `layouts/app.blade.xr`'s `@stack('head')`), not reasoned
out in advance: a `@stack` almost always sits in `<head>`, which is
textually - and therefore in *execution* order, within one generated
function - *before* the `<body>` content containing the `<wire:...>`
mount whose push it's supposed to catch. Draining inline, at the
`@stack`'s own position, ran before the mount's own push was ever
recorded, every time. Fixed by never draining inline: a `Node::Stack`
runtime marker instead writes a NUL-byte-delimited sentinel
(`larust-macros::view::stack_drain_placeholder`) at its own position, and
`expand_resolved` substitutes the real drained content into every one of
that name's sentinel occurrences only *after* the entire template -
including every later `<wire:...>` mount, wherever it sits - has finished
rendering.

**Fix, part 2 - a later live re-render:** `mount()` (`larust-live::mount`)
wraps whatever a component pushes to `'head'` at mount time in an
addressable `<!--wire-head:{id}-->...<!--/wire-head:{id}-->` marker
(`{id}` is the same id as the component's own `data-wire-id`) before
re-recording it into the registry - always, even when empty, so a
component that starts pushing only after an interaction still has
somewhere to land later. A later `wire:model`/`wire:click`/`wire:submit`-
triggered `POST /__larust_wire/{id}` (`routes::update`) has no surrounding
layout being rendered to hand fresh content to, so instead it ships
whatever got freshly pushed as a new `x-wire-head-patch` response header
(base64-encoded - unlike the existing plain `x-wire-redirect` header,
pushed HTML can contain bytes invalid in a raw header value, and silently
dropping it on an encoding failure would reintroduce exactly the failure
this exists to close). The vendored client runtime (`wire-runtime.js`)
reads this header alongside the existing redirect check and patches the
matching marker in `document.head` directly - no new transport, no
per-session channel-naming problem, no connection-timing gap (all three
real drawbacks of routing this through `@live`'s WebSocket broadcast
instead, considered and rejected during design).

**Residual, accepted limitations:**
- Only the `"head"` stack name is wired through the wire-mount marker/
  header path (the registry itself is fully generic; only `mount()`/
  `routes::update`'s marker-wrapping and header are `"head"`-specific) -
  matches the confirmed real shape of the problem; generalizing later is
  small and additive.
- A stack with **any** local, same-tree static push under a given name
  gets no runtime marker at all (see `substitute_stacks`'s own doc
  comment) - today's compile-time-only behavior for that name in that
  tree is left completely untouched, so a cross-boundary dynamic
  contribution under the *identical* name in the *same* tree is dropped,
  not merged with it.
- Naturally only helps a page whose layout actually declares
  `@stack('head')` with no local pushes of its own - the mechanism's own
  precondition, not a bug.

Live-verified end to end, not just unit-tested: `demo/resources/views/
components/post-form.blade.xr` pushes a dynamic `<title>` from `PostForm`'s
own `title` field - proven both on `posts/create.blade.xr`'s initial
render (an `@extends`-based page, the dominant real composition pattern in
this codebase) and on a live re-render via a real `TestClient` POST to
`/__larust_wire/{id}`, asserting the decoded `x-wire-head-patch` header
(`demo/tests/wire_post_form_head_push_test.rs`).

**Static `@push('head')` content is also still hoisted automatically at
`xr convert` time** - `xr convert`'s shell generator (`larust-cli::convert`)
calls `larust_convert::livewire::head_pushes`, which walks a page's whole
`<resource:...>` include tree (transitively - this is what caught
`livewire.elements.sunrise`'s own `sunrise.min.css` link, pushed from
*inside* that resource file rather than at its call site) and embeds any
push whose entire body is plain static text directly into the generated
shell's own `@push('head')`, entirely at conversion time, independent of
the runtime mechanism above.

## Alpine.js `x-data="{...}"` - a property's own value can't call a sibling method

**Symptom:** `theme: someMethod() || fallback` (or any property whose
*value* calls a method defined elsewhere in the same `x-data` object
literal) throws `ReferenceError: someMethod is not defined` - or, if the
call sits on the right of `||`/`&&` with a truthy left operand, the bug is
silent instead: the method is simply never invoked, and no error ever
surfaces.

**Why:** `x-data="{ a: ..., method() {...} }"` is evaluated as a single
JavaScript object-literal expression. Property values are evaluated
left-to-right *while the object is still being constructed* - `this`
inside a property's own value position isn't bound to the (not-yet-
finished) object, and a bare `method(...)` reference doesn't resolve
against sibling keys the way it would inside a `class` body. Both forms
fail; only the short-circuited (`truthy || method()`) one fails silently,
which is what made this easy to miss in a real, shipped template - the
converted app's own `theme: '{{ theme }}' || getCookie('theme')` never
actually read the cookie, since the left operand is always a non-empty
string and `getCookie('theme')` - which would have thrown, had it ever
actually run - never got the chance to.

**Fix:** never call a sibling method from inside another property's own
value in the literal. Use Alpine's `init()` lifecycle method instead - it
runs once Alpine has the object fully constructed and reactive, so
`this.method(...)` works correctly there:
```js
x-data="{
    theme: '{{ theme }}',
    init() {
        const cookie = this.getCookie('theme');
        if (cookie) this.theme = cookie;
    },
    getCookie(name) { /* uses `this` safely - called from init(), not from a sibling value */ },
}"
```
Real fix: `WallabyLarust`'s `components/layouts/app.blade.xr` (plus its
`errors/404.blade.xr` and `errors/500.blade.xr`, which had their own
copy-pasted duplicate of the same broken line).

## `xr dev` restart handoffs: an outlived predecessor never actually exits, and its own Windows Job Object then kills its successor when it's finally force-killed

**Symptom:** two distinct-looking failures, both traced back to the same
root cause. First: after a restart handoff succeeds (`xr dev: rebuilt and
restarted (generation N)`, logged with no error), the *predecessor*
process (generation N-1) never actually terminates - `tasklist` shows its
`.exe` still running, indefinitely, long past its 2-second dev-mode drain
timeout, even though it's no longer serving anything and its own admin
channel has already returned. Second, downstream of the first: if any of
these lingering zombies (or `xr dev` itself) is later force-killed for any
reason - a `taskkill /F`, closing the terminal - the *currently serving*
generation vanishes too, with zero log output: no panic, no shutdown
message, `netstat` shows nothing listening, and the next restart attempt
fails with `couldn't connect to the admin channel ... NotFound` even
though the pipe name itself is computed correctly.

**Why:** two independent bugs stack together.

1. A restart-handoff replacement's `tokio::process::Child` handle is
   deliberately dropped, not awaited, once the handoff succeeds (see
   `lifecycle::handoff::spawn_replacement_and_wait_for_ready`'s own doc
   comment - the whole point is that the replacement outlives this
   process). But on Windows, dropping a `Child` for a process that's
   still running leaves an outstanding exit-watch registration that the
   `#[tokio::main]`-generated wrapper's own `Runtime::drop()` - reached
   the instant `Application::serve()` returns `Ok(())` and `main()`
   itself returns - blocks on indefinitely, for as long as the
   replacement (by design) keeps running. Confirmed empirically, not
   from docs: instrumented every step with `println!` (not
   `tracing::info!` - a replacement's stderr is piped and silently
   drained by its own predecessor, so anything written there never
   reaches a visible log; only stdout, inherited straight through the
   whole handoff chain, actually surfaces) and watched execution reach
   `axum::serve()` returning `Ok`, past every intermediate line, then
   simply stop - the process staying alive with near-zero CPU,
   confirming a genuine blocked wait, not a busy loop or a runtime
   starved of worker threads (`std::thread::available_parallelism()`
   reported 20).
2. `lifecycle::supervisor`'s Windows backend (a Job Object configured
   with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, so the OS kills every
   process still in the job the moment its last handle closes) is
   created *lazily, per-process*, the first time `register()` runs in
   *that* process. Every hop of a handoff chain calls
   `spawn_replacement_and_wait_for_ready`, including server-to-server
   hops (generation N spawning generation N+1 from inside its own
   admin-channel handling) - so before the fix, `register()` ran again
   in generation N's own process, creating a *second*, unrelated job
   solely owned by generation N, and reassigning N+1 into it - instead
   of relying on Windows' automatic behavior where a job member's own
   children automatically join the *same* job with no extra API calls.
   That second job's `KILL_ON_JOB_CLOSE` then fires the moment
   generation N exits, for any reason - including its own eventual,
   expected exit - killing N+1 as collateral damage. This stayed
   invisible for a long time specifically *because* of bug 1: generation
   N never actually exited on its own, so its job handle never closed,
   so the cascade never fired - fixing bug 1 in isolation actually
   *exposed* bug 2 (confirmed directly: a version of this fix with only
   bug 1 addressed reproducibly killed generation N+1 the instant
   generation N-1's `std::process::exit(0)` ran).

**Fix:** two changes, one per bug.
1. `Application::serve()` calls `std::process::exit(0)` directly right
   after `axum::serve()` returns, when `LARUST_DEV_RELOAD` is set - a
   real OS-level termination, no destructors, no waiting for anything -
   instead of returning `Ok(())` and letting the ordinary
   return-from-`main()` path reach the hanging `Runtime::drop()`. Scoped
   to dev-reload only: a production app without the restart-admin-channel
   enabled never hands off a `Child` in the first place, so it never
   needs the bypass.
2. `spawn_replacement_and_wait_for_ready` gained a
   `register_with_supervisor: bool` parameter - `true` only for `xr
   dev`/`xr restart` spawning generation 1 directly (the one hop where
   the spawning process isn't itself already a job member, so there's
   nothing to inherit from), `false` for every later, server-to-server
   hop, which now relies on Windows' automatic job-membership
   propagation instead of creating a competing job of its own.

Verified by rebuilding with the fix and running five consecutive,
realistically-paced rebuild cycles against a real converted app
(`WallabyLarust`): every predecessor generation actually exits
(`tasklist` empty for it within seconds), the server stays reachable
(`HTTP 200`) through every handoff, and no zombies accumulate.

**Left open:** `lifecycle::supervisor`'s Linux backend
(`prctl(PR_SET_PDEATHSIG, ...)`) has the same *conceptual* flaw as bug 2
above - it's armed relative to a process's own immediate parent, which
for generation N+1 is generation N, not `xr dev`/`xr restart` - but
`PR_SET_PDEATHSIG` has no equivalent to Windows' automatic job-membership
propagation to grandchildren, so the Windows fix's approach (register only
once) doesn't carry over; a real fix needs a different mechanism
(reparenting, or an explicit "is my ultimate ancestor still alive" check)
and hasn't been designed or tested here. Not reachable from this Windows
machine to verify either way.

**Update - bug 1's fix was scoped too narrowly, and it wasn't just `xr
dev` affected.** `tests/stale_binary_path.rs` reliably hung (reproduced
repeatedly, across multiple sessions) under `cargo test --workspace` on
this machine - dismissed for a while as flaky-test noise ("kill it, treat
the rest of the run as valid") rather than actually root-caused. Reproducing
it directly (spawn the test alone, watch which real OS processes are still
alive with `tasklist`/`netstat` once it's stuck) showed the *predecessor*
fixture process still alive and still `LISTENING` on its port, long after
the replacement had taken over - bug 1's exact hang, in a process that was
never spawned by `xr dev` at all. Its fixture
(`crates/larust-core/src/bin/zero_downtime_fixture.rs`) calls `.with_
graceful_shutdown(GracefulShutdown { restart_channel: true, .. })` directly
- the same shape a real production app uses for `xr restart`-triggered
zero-downtime deploys - and never sets `LARUST_DEV_RELOAD`. Bug 1's fix
above keyed the `std::process::exit(0)` bypass on `is_dev_reload`, reasoning
(wrongly) that "a production app without the restart-admin-channel enabled
never hands off a `Child` in the first place" - true for restart_channel
being *disabled*, but not the relevant question: a production app *with*
`restart_channel: true` hands off a `Child` exactly the same way `xr dev`
does, is_dev_reload or not, and hit the identical Windows exit-watch hang
with no bypass to save it.

**Real fix:** `Application::serve()` now tracks whether *this specific
process actually handed off a child that outlives it* - an
`Arc<AtomicBool>`, set only on the `AdminOutcome::Handoff` arm inside the
spawned shutdown-listener task, checked after `axum::serve()` returns -
instead of `is_dev_reload`. Covers both `xr dev`'s own reload cycle and a
plain production app's `xr restart` handoff identically, and stays a
correct no-op for a `STOP` command or an OS shutdown signal (neither ever
sets the flag, since neither leaves a still-running child behind). Verified
by re-running `stale_binary_path` directly after the fix: the predecessor
now exits within its drain timeout every time, no more hang.

## `Router::group` silently applies a parent router's top-level middleware to whatever it merges in - wrong tool for combining two independent route trees

**Symptom:** a route mounted via `web_router.group(prefix, |_r| other_router)`
(as opposed to registering routes directly inside the closure) picks up
`web_router`'s own top-level `.middleware(...)` calls - e.g. `demo/routes/
api.rs`'s own doc comment claimed CSRF never reaches `/api/*` routes, but
a `POST /api/tokens` route added there returned `419 CSRF token mismatch`
with no CSRF token sent at all, contradicting that claim. Silent until
this: the only pre-existing `/api/*` route was a `GET`, and `csrf::verify`
only checks state-changing methods, so nothing had ever exercised the
bug before.

**Why:** `Router::middleware(...)` doesn't wrap an entry's `MethodRouter`
immediately - it pushes onto `self.middlewares`, applied uniformly to
*every* entry in `self.entries` at `into_axum_router()` time, regardless
of when each entry was registered relative to the `.middleware()` call
(this is deliberate and tested -
`top_level_middleware_covers_routes_added_both_before_and_after_a_group`
in `crates/larust-http/tests/middleware_dsl.rs`). `Router::group(prefix,
build)` takes `build`'s returned sub-router's entries and merges them
straight into `self.entries` - so once merged, they're indistinguishable
from `self`'s own directly-registered routes, and inherit whatever
`self.middlewares` ends up holding. That sharing is *correct* and wanted
for `.group`'s actual intended use (an auth-gated section within the same
route file, e.g. `demo/routes/web.rs`'s own internal `.group("", |r| {
r.middleware(require_auth)... })`) - the bug was using `.group` to combine
two *unrelated* route trees (`routes::web`/`routes::api`) that each need
their own, fully independent middleware stack, which `.group` was never
designed to provide.

**Fix:** added `Router::merge(prefix, other: Router)` - bakes `other`'s own
top-level middleware into its entries immediately (like `.group` already
does for a closure's sub-router), then marks those entries
`immune_to_parent_middleware` so `into_axum_router()` skips applying
`self.middlewares` to them at all. `demo/src/main.rs` now composes
`routes::web::routes().merge(&app.config().api_prefix,
routes::api::routes())` instead of `.group(...)`. Covered by three new
`crates/larust-http/tests/middleware_dsl.rs` tests, including a literal
`POST` through a CSRF-protected web router merged with an unrelated api
router, asserting `200` with zero CSRF token sent. If you're combining two
route sets that should share middleware, `.group` is still correct; reach
for `.merge` only when they explicitly shouldn't.

## Shared response caching still requires a genuinely public response

**Symptom:** a page wrapped in
`.middleware(larust_http::responsecache::for_minutes(...))` seems to work
and speeds up repeat requests, but visitors can receive HTML that was rendered
for somebody else—such as a login indicator, unread count, or a CSRF token.

**Why:** `for_minutes`/`for_duration` cache a `GET` response by URL only;
they do not implement a `Vary` or per-user cache key. A page that renders
`larust_http::csrf::token`, `is_authenticated`, or another piece of
session-derived state is therefore not one shared response, even if its URL
does not change.

**Guardrail:** the shared cache now refuses to store responses that set a
cookie or explicitly set `Cache-Control: private`, `no-cache`, or `no-store`.
This prevents common accidental cache entries, but it cannot prove a response
is public: a handler can render personalized state without setting a cookie on
that particular response. Treat the check as defense in depth, not permission
to share a page whose contents are uncertain.

**Fix:** use `for_minutes_per_session`/`for_duration_per_session` for an
expensive response that is deliberately per-viewer; they key entries by the
session id (and require `.with_sessions(...)` on the router). Keep plain
`for_minutes`/`for_duration` for content identical to every visitor—such as a
public `GET /sitemap.xml`. The per-session variant does not cache a session's
first-ever request because `tower_sessions` assigns the id during its own
post-processing; caching starts with that session's next request. If the cache
scope is unclear, do not cache the response.

## `Command::new("npm")` fails with "program not found" on Windows even though `npm` works fine from a real terminal

**Symptom:** `std::process::Command::new("npm").args(["run", "build"])...`
fails immediately with an I/O "program not found" error on Windows, despite
`npm --version` working perfectly in the exact same shell/PATH.

**Why:** on Windows, `npm` (like most Node-ecosystem CLIs) is installed as
a `.cmd` batch-file shim, not a real `.exe`. An interactive shell resolves
a bare `npm` to `npm.cmd` itself, via `PATHEXT`-aware command lookup - but
`std::process::Command` calls `CreateProcess` directly, which does **not**
consult `PATHEXT` the way a shell's own command resolution does, so it
never finds `npm.cmd` from the bare name `"npm"`. Found building `xr
deploy`'s frontend-asset-build step (`deploy.rs`), where this failed
immediately in a real end-to-end test despite working from a terminal by
hand seconds earlier.

**Fix:** on Windows specifically, spawn `"npm.cmd"` (still resolved via
`PATH` normally) instead of the bare `"npm"`; every other platform's `npm`
is a real executable, so the bare name works there. See
`deploy.rs::build_frontend_assets`'s `let npm = if cfg!(windows) {
"npm.cmd" } else { "npm" };`. The same applies to any other Node-ecosystem
CLI shelled out to directly (`npx`, `yarn`, `pnpm`, ...), not just `npm`.

## Cargo workspace-dependency feature inheritance is additive-only - a member can't subtract a feature the workspace-level entry already lists

**Symptom:** a crate declares `some-dep = { workspace = true, default-
features = false }`, expecting to opt out of whatever `[workspace.
dependencies] some-dep` turns on by default - but the crate still gets
built with those features active anyway, silently. Building with `cargo
check` even prints a warning naming exactly this ("`default-features` is
ignored for `some-dep`... this could become a hard error in the future"),
easy to miss among other build output.

**Why:** when a workspace-level `[workspace.dependencies]` entry declares
an explicit `features = [...]` list, every member that inherits it via
`{ workspace = true }` gets that *entire* list unconditionally - a
member's own `default-features = false` only has any effect if the
workspace-level entry *also* specifies `default-features` itself; a
member can only ever *add* features on top of the workspace-level entry's
own list, never subtract from it. Found trimming `sqlx`'s compiled-in
database backends per generated app (`xr new`'s `DEPLOY_TYPE`-adjacent
dependency-footprint work): the workspace-level `sqlx` entry declared
`features = ["runtime-tokio", "sqlite", "mysql", "postgres", "any",
"derive"]`, so no member's own `default-features = false` could ever
un-select `mysql`/`postgres`, confirmed by the exact warning above.

**Fix:** for a dependency you need genuine per-member feature *exclusion*
on (not just additions), don't use `{ workspace = true }` for that specific
line - pin the version directly instead (`sqlx = { version = "0.9.1",
default-features = false, features = [...] }`), at the cost of that one
dependency's version no longer being centrally managed for that crate. See
`larust-orm/Cargo.toml`'s own `sqlx` line and its comment for the full
reasoning, including the *second*, independent gotcha this same effort ran
into (any single other unguarded edge to the same crate elsewhere in the
workspace re-activates the feature you just excluded, since Cargo features
are global per build - worked around there by narrowing the *default*
feature itself rather than chasing down every edge).

## `xr dev`'s auto-reload silently resubmits a stale POST, surfacing as a bare "CSRF token mismatch" with no page content at all

**Symptom:** while running `xr dev`, an open browser tab occasionally
lands on a completely bare, unstyled "CSRF token mismatch" (419) with no
navigation and no way to get back to the app - reported live, not as a
hypothetical: it happens on what looks like an ordinary reload, not a
real page load.

**Why:** `csrf::verify` (`larust-http/src/csrf.rs`) only ever checks
POST/PUT/PATCH/DELETE - a GET page load can never trigger it. So this only
happens when the browser actually *resubmits* a stale POST. Every one of
`xr dev`'s live-reload scripts (`larust_view::runtime`,
`larust_core::error_pages`, `larust-cli`'s `dev_placeholder`) calls
`location.reload()` once the dev-reload `EventSource` reconnects after a
rebuild - and `location.reload()` deliberately reissues the request with
whatever HTTP method got the *current* document there in the first place.
A tab sitting on a page that's the direct render of a POST (no redirect
after it - a real, common pattern; the classic reason a browser shows
"Confirm Form Resubmission" on a manual refresh) silently re-POSTs the
instant *any* unrelated file save elsewhere in the app triggers a rebuild,
with a CSRF token that's had no particular reason to still be valid.
Compounding it: `csrf::reject()` returned bare plain text with no HTML at
all, so the resulting page had nothing on it to navigate away with either.

**Fix:** swap `location.reload()` for `location.replace(location.href)`
in all three dev-reload scripts - the standard technique for forcing a
fresh GET navigation without resubmitting whatever method got you to the
current page. Also gave `csrf::reject()` real (if minimal) HTML with a
link home, since a *genuine* resubmission (unrelated to `xr dev` - a user
manually refreshing a POST-rendered success page) can still reach it and
deserves more than bare text. `larust-http` has no dependency on
`larust-core` (the reverse would be a cycle), so this couldn't reuse
`error_pages`'s own branded shell - a small, self-contained page was the
right scope for one status code, not a new cross-crate architecture.

## `cargo build --message-format=json-render-diagnostics`'s own `compiler-message` JSON events don't reliably carry every diagnostic - a hard parse error never appears there at all

**Symptom:** code that captures `cargo build`'s JSON output stream
(`--message-format=json`/`json-render-diagnostics`) looking for
`{"reason":"compiler-message", ...}` events to recover a failed build's
actual error text works fine for a type error, an unused-import warning,
etc. - but returns *nothing* for a plain syntax error (a stray character,
a missing semicolon), even though the build genuinely failed and the human
-readable error text is clearly visible on `stderr`.

**Where this mattered:** `xr dev`'s own build-failure reporting (`dev.rs`)
originally parsed `compiler-message` events this way to give a failed
build's `Err` real content instead of a bare "exited with a non-zero
status". It worked in every manual test that used a *type*-level mistake -
until a real, live report of "the build failed, gave no reason" led to
testing it against a genuine syntax error instead: `grep -c
"compiler-message" <captured stdout>` came back `0` for a build that
`rustc` unambiguously failed on, confirmed directly (`cargo build
--message-format=json-render-diagnostics 2>stderr.log 1>stdout.log`
against a deliberately broken file, not assumed from docs) - the entire
diagnostic, "Compiling ..." progress line included, only ever reached
`stderr`, as plain rendered text with no JSON counterpart at all.

**Fix:** don't rely on `compiler-message` JSON events for a failure's
error *text* at all - read `stderr` directly instead (piped, then relayed
line-by-line to this process's own `stderr` on a background thread so a
developer watching the terminal still sees live output exactly as before,
while the same lines are also captured into a buffer used as the failure's
`Err` content). `--color=always` forces cargo to still colorize that
relayed output despite `stderr` no longer being a real inherited terminal
handle (which would otherwise auto-disable color); the *captured* copy
gets ANSI codes stripped back out separately, since it can end up
somewhere that renders raw escape codes as garbled text (`xr dev`'s own
placeholder page). `compiler-artifact` events (used to find the built
binary's exact path) are unaffected by any of this - that specific event
kind does appear reliably on `stdout`, this gap is specific to
`compiler-message`. See `dev.rs`'s `build()`/`format_build_failure`.

## A typo'd CLI subcommand silently started the web server instead of failing, since M0 (fixed)

**Symptom:** `cargo run -- migrat` (a typo of `migrate`) - or any other
unrecognized first argument - didn't error. It started the web server, as
if no subcommand had been given at all. This was true of every generated
app, `demo`, and `examples/blog` alike, in every milestone before M67,
and had simply never been noticed: a developer who mistypes a subcommand
they run often enough (`migrate`, `queue:work`) usually catches the
mistake immediately from the *absence* of the output they expected, but
nothing in the process itself ever pointed at the actual cause.

**Why:** `main.rs`'s dispatch chain has always been a flat sequence of
`if command.as_deref() == Some("...") { ...; return Ok(()); }` checks for
each fixed subcommand, unconditionally falling through to `serve()` at
the end if none matched - there was never an arm for "this was `Some(_)`,
but not `None` and not any of the above," so a name matching nothing
looked identical, at the bottom of the chain, to no subcommand having
been passed at all.

**Fix:** closed as a side effect of adding `larust-console`'s named
command dispatch (M67), not a standalone patch - the new
`routes::console::commands().dispatch(name, args)` call needed a real
"nothing matched" branch to fall into anyway (a name matching neither a
fixed subcommand nor a registered `Command`), and that branch now
`eprintln!`s a clear error and exits non-zero instead of reaching
`serve()`. Applies to the generated scaffold template
(`crates/larust-cli/src/scaffold.rs`) and both hand-maintained reference
apps (`demo`, `examples/blog`) alike, confirmed identical in shape across
all three.

## The generated scaffold template used `Application::new()`, not `at_root()`, despite `demo`/`examples/blog` already having moved on (fixed)

**Symptom:** none visible under the documented usage flow (`cd
examples/myapp && cargo run`) - only surfaces if a scaffolded app is ever
run a different way, e.g. `cargo run -p myapp` from the *workspace*
root without `cd`-ing into the app first. `.env` silently fails to load
(every config value quietly falls back to its hardcoded Rust-side
default instead), and `database/migrations`/the sqlite file/`public/`/
`storage/` all resolve against the wrong directory - each failure mode
individually looking like an unrelated, unexplained config or
missing-file problem, not a shared root cause.

**Why:** `larust_core::Application::new()` resolves every one of those
paths against `AppPaths::default()`, which is a thin wrapper around
`std::env::current_dir()` - genuinely process-cwd-relative.
`Application::at_root(root, config)` exists specifically to fix this
(`AppPaths::new(root)`, independent of cwd), and its own doc comment says
outright: "New binaries should prefer this over `new()`." `demo`/
`examples/blog` were already written against `at_root` (each passing
`env!("CARGO_MANIFEST_DIR")`, a compile-time constant Cargo sets per
*package* - correct for either the `main.rs` binary target or the
`lib.rs` library target of the same package) - but the *generated*
scaffold template was never brought up to the same standard, so every
freshly-scaffolded app inherited the weaker, cwd-dependent behavior
`demo`/`examples/blog` had already moved past. Found by deliberately
auditing the scaffold template against the two hand-maintained reference
apps side by side, not by hitting the symptom live.

**Fix:** the generated `lib.rs` gained a `pub fn paths() ->
larust_core::AppPaths` helper (`AppPaths::new(env!("CARGO_MANIFEST_DIR"))`),
`application()` now calls `Application::at_root(...)` instead of
`::new(...)`, and `connect_database()`'s sqlite-URL resolution and every
CLI-subcommand's `database/migrations`/`database/db.redb` path in
`main.rs` were rewritten to resolve through `paths()` - mirroring
`demo`/`examples/blog`'s own already-correct `database_url(paths)`
helper exactly, copied over rather than reinvented. One real ordering bug
surfaced while making this change, not before: `main_rs()`'s own
`.replace("__CRATE__", ...)` used to run *before* `__DB_MAIN_RS_SNIPPET__`
was spliced in, so a `__CRATE__::paths()` token newly added inside that
snippet would never have been substituted - fixed by swapping the two
`.replace(...)` calls' order, confirmed by generating a real app with
`--features db` and reading the actual output rather than assumed correct
from the code alone.

## `xr new --workspace` silently wrote a broken `Cargo.toml` when the new app and the workspace checkout are on different drives (fixed - twice)

**Symptom:** `xr new <path-on-one-drive> --workspace <checkout-on-another-drive>`
(Windows only) reported success, but the generated `Cargo.toml` failed to
build with Cargo's own `"invalid path url"` error. The embedded dependency
looked like `path = "//?/E:/vsprojects/Larust/crates/larust-core"` - an
absolute path carrying `canonicalize()`'s own `\\?\`-prefixed verbatim
syntax, not the ordinary `path = "../../crates/larust-core"` every
same-drive scaffold produces.

**Why:** `scaffold()` canonicalizes both the new app's root and the
workspace checkout's root, then hands them to `pathdiff::diff_paths` to
compute a relative dependency path. The existing code already anticipated
failure here - `.with_context(|| "...target and workspace may be on
different drives")` - but that's wrapped around `?` on an `Option`, and
`diff_paths` **never actually returns `None`** for this. Confirmed
directly (not assumed): given two canonicalized absolute paths with no
common root - the real case, a new app on `C:` and a workspace checkout on
`E:` - `diff_paths` silently falls back to returning the *source* path
completely unchanged, still absolute. The intended error branch is dead
code for the one real failure mode it names; instead the broken absolute
path sails straight through into the generated `Cargo.toml`, surfacing
three steps later as Cargo's own unrelated-looking `"invalid path url"`
rather than a clear message naming the real cause.

**First fix attempt (wrong, caught by CI, not shipped as-is):** checking
`rel.is_relative()` after `diff_paths` and `ensure!`-ing on it directly -
failing fast with a message naming both paths and telling the operator to
put the app and workspace on the same drive. This passed every local test
and a real manual cross-drive reproduction - but broke CI on the very next
push: `windows-latest`'s hosted runner checks this repo out to `D:` while
`TEMP` resolves to `C:`, and `xr convert`'s own `run()` *deliberately*
resolves the workspace from its compile-time checkout regardless of
wherever `--out` points (see that function's own doc comment - the
destination is meant to live anywhere, not nested under this checkout).
That's a real, legitimate cross-drive case, not a mistake - and the first
fix rejected it outright, something no local test caught since this
machine's own `TEMP` happens to share a drive with the checkout.

**Real fix:** no relative path is *expressible* across Windows drive
letters, full stop - but that was never actually the problem. Confirmed
directly against a real scratch crate: a plain **absolute** path
dependency (`path = "E:/vsprojects/Larust/crates/larust-core"`, no
prefix) resolves and builds correctly, cross-drive included. The only
thing that ever broke was `canonicalize()`'s own `\\?\` verbatim prefix
riding along in the fallback - so `crate_dependency` now strips exactly
that prefix (`strip_verbatim_prefix`, a no-op on Unix and for any path
that never carried it) and falls back to a clean absolute path instead of
erroring, only when `diff_paths` couldn't produce a relative one in the
first place. Same-drive scaffolding (the common case, including
everywhere inside the workspace checkout itself) is completely unaffected
- it never reaches this fallback at all. Verified with a real end-to-end
`xr convert` run with `--out` on `C:` against this `E:`-rooted checkout:
the generated `Cargo.toml` carries the clean absolute path and the
resulting app `cargo check`s successfully.

## `xr dev` can hang completely silently, with zero output, before it ever prints anything - and closing/reopening the terminal never fixes it

**Symptom:** reported directly: running `xr dev` on a real project silently
failed, with no error, no output at all - and no amount of closing and
reopening the terminal resolved it. Every subsequent attempt hung the same
way.

**Why:** two compounding gaps, found by tracing `run()`'s own first few
lines rather than guessing. `run()`'s very first substantial action -
before a single `println!` of its own - is `stop_any_previous_generation`,
which asks whatever's already listening on this app's admin channel to
stop (see that function's own doc comment: a stale generation surviving a
closed terminal/IDE window is an expected, already-anticipated case on
Windows, since nothing ties a spawned child's lifetime to the console that
started it). The client-side round trip behind that call
(`admin_client::send_command`) had **no timeout at all** on either
platform: it would connect successfully to a *stuck* process's still-open
admin channel (as opposed to no process at all, which fails fast on
connect) and then block forever writing the command and reading a
response that was never coming. Since this runs before `run()` prints
anything, the hang was completely invisible - and since the stuck process
from the previous session was still sitting there, every later attempt
hung identically, immune to closing and reopening the terminal (a fresh
`xr dev` process, but the same unresponsive predecessor on the other end
of the channel). Separately, and compounding any hang that *did* have
partial output: none of `xr dev`'s ~20 status lines ever explicitly
flushed stdout/stderr - fine when attached to a real console (line-
buffered by default), but `std::io::Stdout`/`Stderr`'s buffering is TTY-
dependent, and piped through many IDE-integrated terminals or wrapper
scripts, output sits in a much larger buffer that's only flushed on
buffer-full or process exit - so any line printed just before a genuine
hang could stay invisible until a forced kill discarded the buffer
entirely, unflushed.

**Fix:** two changes, one per gap.
1. `admin_client::send_command` now bounds the whole write-command/read-
   response round trip in a `RESPONSE_TIMEOUT` (5s, generous relative to
   how fast a healthy app actually responds - one line over an
   already-open local pipe/socket) on both platforms: `std::os::unix::net
   ::UnixStream::set_write_timeout`/`set_read_timeout` on Unix,
   `tokio::time::timeout(...)` wrapping the write/read on Windows (a
   named pipe has no built-in socket-level timeout to set directly). A
   timeout now surfaces as a clear "timed out waiting for a response...
   the process on the other end may be stuck" error instead of hanging -
   `stop_any_previous_generation` already treats any `send_command`
   failure as "nothing to stop, proceed" (it's best-effort, see its own
   doc comment), so `xr dev` now degrades to its existing port-fallback
   path instead of hanging, the moment the stuck predecessor is actually
   holding the port too.
2. Every user-facing status line in `crates/larust-cli/src/dev.rs` now
   goes through a `status!`/`status_err!` macro (a thin `println!`/
   `eprintln!` wrapper that flushes immediately after) instead of the
   bare macros directly, so whatever already ran stays visible on screen
   even if something later genuinely hangs.

Verified with a real end-to-end test
(`admin_client::tests::a_connected_but_unresponsive_admin_channel_times_out_instead_of_hanging_forever`,
both platforms): a fake admin-channel server that accepts a connection
and then deliberately never reads or writes anything - the exact "stuck
process" scenario - now returns a clear timeout error in ~5s instead of
never returning at all.

## A second `Authenticatable` type that doesn't override `GUARD` silently shares the default guard's session slot

**Symptom:** an app adds a second `Authenticatable` type (say, `Admin`,
for multi-guard auth) but forgets to override `Authenticatable::GUARD`.
Logging in as an `Admin` appears to work, but it also logs the `User`
guard in as the same underlying id - `Auth<User>` and `Auth<Admin>` now
resolve to whatever was logged in *most recently*, not two independent
sessions.

**Why:** `Authenticatable::GUARD` defaults to `"web"` specifically so a
single-guard app never has to think about it (see
`larust_auth::guard::session_key` - `"web"` maps to the exact
`"_auth_user_id"` key this framework has always used, so upgrading to a
version with multi-guard support doesn't invalidate existing sessions).
That default is per-*type*, not automatically unique across every type
that implements the trait - there's no reflection-based registry this
framework could use to notice two types share a guard name, the same
reason `larust-permissions`' own `RoleName`/`PermissionName` marker
traits can't catch a colliding name at compile time either. Two
`Authenticatable` types that both use the default `"web"` guard are, as
far as session storage is concerned, the same guard.

**Fix:** every `Authenticatable` type beyond the first one in an app must
explicitly override `GUARD` to a distinct name:

```rust
impl Authenticatable for Admin {
    const GUARD: &'static str = "admin";
    // ...
}
```

See `docs/digging-deeper/authentication-and-authorization.md`'s "Multiple
guards" section for the full pattern (`login`/`check_for::<U>`/
`logout_for::<U>`, `require_auth_for::<U>`, and `Auth<U>`/`user::<U>`
already resolving through `U::GUARD` automatically).

## Session writes on every page view + a 10-connection SQLite pool = cascading "database is locked" errors under real traffic

**Symptom:** reported directly, from a real app running on SQLite:
`sqlx::query`'s own "slow statement" warnings climbing from a few hundred
milliseconds into the 5-17 second range, then hard failures -
`ERROR tower_sessions_core::session: error returned from database: (code:
5) database is locked` - occurring together with `WARN larust_core::
application: drain timeout elapsed; forcing exit with any remaining
connections dropped`. Not an edge case under adversarial load - this
reproduced under the app's own ordinary traffic.

**Why - two independent, compounding causes:**

1. **Session writes happened on far more requests than expected.**
   `tower_sessions` only saves a session when `Session::is_modified()` is
   true (confirmed by reading its own `service.rs` - `always_save`
   defaults to `false`), so a page that never touches the session
   shouldn't write at all. But the common Laravel-style "check for a
   flashed success/error message on every response" pattern - present in
   this framework's own `demo`/`examples/blog` reference apps and in `xr
   new`'s own scaffolded `PostController`/`AuthController` templates -
   called `session.remove::<String>("success")` unconditionally on *every*
   visit to the page, whether or not a message was actually queued.
   `tower-sessions-core`'s own `Session::remove_value` sets its internal
   `is_modified` flag *before* even checking whether the key was present
   (confirmed by reading its source directly, not assumed) - so a flash
   check that finds nothing to show still marks the session dirty, and
   `tower_sessions` writes it back anyway. The result: every single page
   view that checks for a flash message - which, in a Laravel-shaped app
   copying this pattern, is most of them - writes to the `sessions` table,
   not just the page views that actually redirected in with one.
2. **SQLite's connection pool was sized the same as MySQL/Postgres's** -
   `larust_orm::pool::connect` used `max_connections(10)` unconditionally.
   SQLite has exactly one write lock for the whole database file, no
   matter how many connections a pool hands out - WAL mode (already
   enabled here) lets readers avoid blocking on a writer and vice versa,
   but never lets two writers proceed at once. A 10-connection pool
   against SQLite doesn't add write throughput; it just means up to 10
   connections can simultaneously discover the lock is held and enter
   SQLite's own `busy_timeout` retry loop at the same moment - a
   thundering herd with no upside, since only one of them was ever going
   to get the lock regardless. Under (1)'s inflated write volume, this
   pushed individual statements' wait times well past the 5s
   `busy_timeout` and into outright `SQLITE_BUSY`/"database is locked"
   errors. The `drain timeout elapsed` warning alongside it fits the same
   story: an in-flight request stuck for 10+ seconds waiting on its own
   session write can easily outlast a graceful-shutdown drain window,
   especially compounded by a zero-downtime restart handoff briefly
   running two processes' pools (up to 20 connections combined, in the
   unfixed version) against the same SQLite file at once.

**Not the cause, ruled out directly:** `SESSION_DRIVER` (a real Laravel
env var - `file`/`array`/`redis`/`database`) is not read anywhere in this
codebase at all; sessions always live wherever `DB_CONNECTION` points, a
deliberate design choice (see `larust_http::session`'s own module doc
comment - no in-memory driver exists specifically so a deploy never
silently logs everyone out). Setting `SESSION_DRIVER=file` in `.env` was a
reasonable thing for a Laravel-familiar developer to try, but it was
always a silent no-op with zero feedback - a real, separate gap in its own
right (see the fix below), just not what actually caused the lock
contention.

**Fix, three parts:**

- `larust_http::session::take::<T>(&session, key)` - a new helper that
  checks `Session::get_value` first and only calls `Session::remove` when
  the key is actually present, avoiding the phantom-dirty-write entirely.
  `demo`, `examples/blog`, and `xr new`'s own scaffold templates
  (`larust-cli::scaffold`) all switched from bare `session.remove(...)` to
  this for their flash-message reads.
- `larust_orm::pool::connect` now sizes SQLite's pool at exactly 1
  connection (MySQL/Postgres keep 10) - a well-established sqlx+SQLite
  pattern, not a Larust-specific workaround: funneling all access through
  sqlx's own async connection-acquire queue instead of SQLite's blocking
  busy-handler retry loop eliminates the thundering herd entirely, since
  there's nothing left *within this process* to contend with. `WAL`/
  `busy_timeout` stay set regardless - real protection against a genuinely
  separate process (another Larust generation during a restart handoff,
  or a separate tool) briefly holding a connection to the same file, which
  a single connection within *this* process can't prevent.
- `Application::new()` now warns once, at startup, if `SESSION_DRIVER` is
  set in the environment at all - it still does nothing (sessions still
  always use `DB_CONNECTION`, unchanged), but the no-op is no longer
  silent.

**Follow-up: `SESSION_DRIVER=file` is now real**, added directly because
of this incident - a database isn't the only way to persist a session
across a restart; a plain file survives one exactly as well, without the
footgun an in-memory store has (see `larust_http::session`'s own module
doc comment). `larust_http::session::FileSessionStore` writes one file per
session under `storage/sessions/`, chosen by `Config::session_driver`
(`larust_core::application::warn_if_session_driver_is_unsupported`
replaced the warning described above - it now only fires for a genuinely
unsupported value, not for `"file"` itself). An app that hit this exact
lock-contention incident now has a real way out that doesn't require a
different database engine: switch to `SESSION_DRIVER=file` and session
writes stop touching SQLite at all. See
`docs/the-basics/middleware-sessions-and-csrf.md` for the full picture.

**Verification, and an honest limit on it:** `larust-http`'s session tests
include a concurrent-writes sanity check (32 simultaneous `save()` calls
against a real SQLite-backed store) confirming the fix doesn't itself
introduce a deadlock or dropped write. It does *not* reproduce the
original failure - on fast local storage with `busy_timeout` already set,
even the old `max_connections(10)` absorbed a burst this size (confirmed
directly: reverting the cap back to 10 and rerunning the same scenario,
even at much higher concurrency, still passed). The original incident
needed sustained real traffic and very likely slower disk I/O and/or a
zero-downtime restart handoff running two processes' pools against the
same file at once - none of which a quick in-process test can cheaply
reproduce. The fix is adopted on the strength of the reasoning (SQLite's
single writer lock makes a >1 connection pool provide no benefit while
adding contention) and established sqlx+SQLite practice, not because this
repo's test suite reproduces the exact failure - worth knowing if this
area ever needs revisiting.

## A restart-handoff replacement's stderr is reserved for one line - a stray `eprintln!` on it gets silently discarded, forever, from the second generation on

**Symptom:** reported directly, from a real app: `storage/logs/larust.log`
(`LOG_CHANNEL=file`) had silently stopped updating at some point, with
absolutely no diagnostic anywhere explaining why - no error, no warning,
nothing in the file, nothing on the terminal.

**Why:** `lifecycle::readiness::announce_ready`'s own doc comment
documents a real, load-bearing invariant: a restart-handoff replacement's
stderr carries *exactly one line* (`__LARUST_HANDOFF_READY__`, the
readiness handshake) and nothing else, ever, in the ordinary case -
routine `tracing_subscriber` output goes to stdout instead, specifically
so the parent (`lifecycle::handoff::spawn_replacement_and_wait_for_ready`)
can pipe *only* stderr to scan for that one marker without breaking the
replacement's own stdout-based logging once the marker's found and the
pipe's read end would otherwise close under it. Once found, the parent
keeps draining that same stderr pipe in the background for the rest of
the replacement's life - necessary, since an unread pipe fills its OS
buffer and blocks the child's next write to it - but the old code just
discarded every drained line outright (`while let Ok(Some(_)) =
lines.next_line().await {}`).

`logging::init`'s own fallback path - reached whenever
`RotatingFileWriter::open` fails to open `storage/logs/larust.log` (a
permissions problem, a not-yet-creatable parent directory, disk full,
anything) - used a bare `eprintln!` to report that failure. `eprintln!`
writes to *real* stderr, directly violating the "reserved for one line"
invariant above. For the very first generation of a process (started
directly, not as a handoff replacement), this is harmless - nothing
reads that stderr specially. But for *every* generation after the first -
which, under `xr dev`'s rebuild-and-restart-on-every-save cycle, is
almost immediately, and under production `xr deploy`, is every later
hot-swap - this line lands directly in the parent's drain loop and simply
vanishes. The app silently falls back to logging via stdout for that
process's entire remaining life, with the one diagnostic that would
explain the fallback erased the instant it was written.

Confirmed as the actual mechanism, not assumed: a unit test
(`lifecycle::handoff::tests::
forward_drained_lines_hands_every_line_to_the_sink_instead_of_discarding_it`,
using an in-memory `tokio::io::duplex()` pair, not a real spawned
process) fails immediately and deterministically against the original
`while let Ok(Some(_)) = ... {}` code, and passes against the fix.

**Fix, two parts:**

- `logging::init`'s fallback path now initializes the stdout-only
  subscriber *first*, then reports the failure via `tracing::warn!` (not
  `eprintln!`) - routing it through `tracing_subscriber`'s default writer
  (stdout, correctly `Stdio::inherit()`'d down the whole handoff chain)
  instead of the reserved-for-one-line stderr pipe.
- `spawn_replacement_and_wait_for_ready`'s background drain loop now
  forwards every line it reads to this process's own real stderr
  (`forward_drained_lines`, a small generic helper extracted specifically
  so the fix itself is unit-testable without spawning a real process)
  instead of discarding it. Defense in depth, not the primary fix: nothing
  *should* ever reach this loop in the ordinary case, but "should" isn't
  "does" - this is exactly what just violated that assumption, and
  forwarding instead of discarding means a *future* violation stays
  visible instead of disappearing the identical way.

**Separately, worth knowing, not yet changed:** `xr deploy --run`'s
`start_detached` sets `Stdio::null()` on the very first generation's own
stdout/stderr (needed so the detached child doesn't print into `xr
deploy`'s own terminal - see that function's own doc comment). Since
every later handoff replacement's stdout is `Stdio::inherit()`'d from its
immediate parent, and each parent in this chain traces back to that first
`Stdio::null()`, the *entire* lifetime of an app started this way has its
stdout wired to the null device - meaning `LOG_CHANNEL`'s default
(`"stdout"`) produces zero visible output, ever, for an app deployed this
specific way, unless `LOG_CHANNEL=file`/`stack` is set explicitly. `xr
service:install`-managed deploys don't have this problem (systemd's own
default `StandardOutput`/`StandardError` forward to the journal, not
`/dev/null`) - only the plainer `xr deploy --run` path does. This is a
real, separate design question (should `start_detached` default
`LOG_CHANNEL` to `"file"` when unset? redirect to a file instead of
`/dev/null`? just document it loudly in `RELEASING.md`/`docs/the-basics/
error-handling.md`?) rather than a bug with one obvious fix, and hasn't
been resolved yet - flagging it here so it isn't lost.

## `xr service:install`'s unit file snapshots a release path that `xr deploy` will eventually delete out from under it

**Symptom:** reported directly, from a real production VPS: the site went
down after a routine reboot (an unrelated firmware-update reboot the host
provider runs automatically every morning) and never came back on its own.
`systemctl status` showed the unit failing immediately with
`status=203/EXEC` - systemd couldn't even `exec` the configured program.

**Why:** `xr service:install` resolves `storage/releases/current` *once*,
at install time, and writes that literal, resolved path (e.g.
`/srv/blog/storage/releases/release-5`) directly into the generated unit
file's `ExecStart=` line. Every *later* `xr deploy` does two things that
unit file has no way to know about: it moves the pointer to a new release,
and (`release_slots::prune`, `KEEP_GENERATIONS = 3`) unconditionally
deletes any release older than the 3 most recent - with no awareness that
a systemd unit might still name one of them. The already-running process
is completely unaffected by its own binary file being deleted (Linux
doesn't care that an already-`exec`'d file was removed from disk - the
same fact `xr dev`'s own release-slot rotation already relies on
elsewhere), so this stays entirely invisible right up until the *next*
time systemd itself has to start the unit fresh - a crash, or, as
reported, a full reboot - at which point it tries to `ExecStart` a path
that no longer exists. This isn't a rare edge case: it's guaranteed to
happen on *every* server running more than `KEEP_GENERATIONS` deploys past
whenever `xr service:install` was originally run, which any actively-
maintained app crosses quickly.

**Fix:** `unit_file_contents` no longer embeds a resolved release path at
all. `ExecStart` now reads `storage/releases/current` itself, fresh, every
time systemd actually starts the service (`ExecStart=/bin/sh -c 'exec
"$(cat <pointer-path>)"'`) - the exact same pointer file `lifecycle::
handoff::resolve_binary_path()` already re-reads on every zero-downtime
restart handoff, just re-read here too instead of snapshotted once at
install time. A real symlink was considered and rejected: it would need
`xr deploy` to separately remember to keep it updated, and a version of
`xr deploy` that forgot to would silently reintroduce the identical
staleness this fix exists to close - reading the pointer file directly has
no second file to fall out of sync. `/bin/sh`/`cat` are both POSIX-
guaranteed on any machine `systemctl` itself already requires, so this
adds no new dependency.

**Update:** `ExecStart=/bin/sh -c 'exec "$(cat <pointer-path>)"'` was
itself superseded (not a regression of this fix - the "always re-read
the pointer fresh" property it establishes is still exactly right and
still true) by `xr __boot-release` once a *different* real incident
surfaced: that raw `exec` has zero validation that the pointer's target
is actually a runnable binary. See the next entry.

## `xr service:install`'s `ExecStart` had no validation at all - a corrupted release crash-looped forever with no fallback

**Symptom:** reported directly, from local testing: a release file got
corrupted, and the service got stuck in a startup loop -
`systemctl status`/`journalctl -u <unit>` showed the exact same failure
repeating every `RestartSec=2`, forever, with nothing ever trying
anything different.

**Why:** the fix in the entry above correctly closed the *stale snapshot*
problem (re-reading `storage/releases/current` fresh on every start
instead of a resolved path that `prune` would eventually delete), but
`ExecStart=/bin/sh -c 'exec "$(cat storage/releases/current)"'` still had
no validation whatsoever of what it was about to run. If the pointer's
target is missing, truncated (a disk-full write, a copy killed partway
through `release_slots::publish`'s own `std::fs::copy`), or has lost its
executable bit, `exec` simply fails, `sh` exits non-zero, and
`Restart=on-failure`/`RestartSec=2` reruns the *exact same* broken
command every two seconds - forever, since nothing about the retry ever
changes what it's retrying. Unlike `lifecycle::handoff`'s own replacement-
spawning (which already handles a bad replacement binary safely - a
failed spawn or early crash just means the *old* process keeps serving),
this is the cold-boot/crash-restart case where there's no old process
already running to fall back to - only whatever else happens to still be
sitting in `storage/releases/`.

A fork-and-watch supervisor (spawn the candidate, wait a few seconds to
see if it's still alive, decide from that) was considered and rejected:
it would mean this process either becomes a long-lived parent (the exact
"who does `systemd` actually track as `MainPID` once something outlives
a `Type=simple` unit's own tracked process" fragility the handoff-
specific entries elsewhere in this file already document for a related
problem) or has nothing to hand a confirmed-good child off to anyway,
since nothing has bound a listener yet at this point to hand off.
`lifecycle::readiness::announce_ready`'s own handoff-readiness marker
doesn't help either - it's deliberately gated on `INHERIT_LISTENER_ENV`
and never fires on an ordinary cold boot.

**Fix:** `ExecStart` now runs `xr __boot-release` (`boot_release.rs`) - a
hidden internal command, not a stable CLI surface - which validates the
pointer's own target *before* ever handing it to `exec`: exists, non-
empty, the Unix executable bit set, and the first four bytes are the ELF
magic (`\x7fELF`). Cheap and static, deliberately not a real spawn-and-
watch (catches exactly the reported failure class - missing/truncated/
non-executable - without the supervisor complexity rejected above). If
that fails, it walks backward through every other release already on
disk (newest first) for the next one that passes the same check, rewrites
the pointer to it, deletes the bad one, logs loudly (visible via
`journalctl`, never silent), and triggers `xr deploy` in the background
(detached, not awaited) so a fixed build is ready for the next restart -
bounded to one trigger per distinct bad release via a small sentinel file
(`storage/releases/.last-rebuild-triggered-for`), so a persistently
broken build can't spawn a fresh rebuild on every single 2-second retry.
Only then does it `exec` into the validated binary - still one direct
process-image replace, same `MainPID`, exactly like the line it replaces,
just a validated one. If literally nothing on disk passes validation, it
logs loudly and exits non-zero - `Restart=on-failure` is still the
correct, intentional final backstop for a genuinely unrecoverable state,
not something to mask. An already-installed unit from before this existed
needs `xr service:install` re-run to pick up the new `ExecStart` line -
not auto-upgraded, since silently rewriting a running production unit
file is exactly the kind of thing this project's own standing conventions
say never to do unasked.

## `xr deploy`/`xr dev` never explicitly set a published release's file permissions

**Symptom:** found investigating the incident above, on the same server:
even after fixing the stale `ExecStart` path, every file in the deployed
project - including the published release binary itself - had been reset
to mode `644` (no execute bit at all) by an unrelated admin-panel "fix
account permissions" tool, which the hosting control panel's own audit log
confirmed had run. `systemd` failed the exact same way (`status=203/EXEC`)
for the identical reason: it can't execute a file with no execute
permission, regardless of whether the path itself is correct.

**Why:** `release_slots::publish` copies the freshly-built binary into a
new release slot via a bare `std::fs::copy`, which preserves whatever
permissions the *source* file already had, but never explicitly asserts
what the *published* file's permissions should be. In the ordinary case
this is invisible - `cargo build`'s own output is already executable, so
the copy just happens to inherit that - which is exactly what let this go
unnoticed: nothing about a normal deploy ever needed this to be explicit,
right up until something else (here, an external tool with no relationship
to Larust at all) came along afterward and changed it.

**Fix:** `release_slots::publish` now explicitly sets the published
release's mode to `0o755` (Unix only - a no-op on Windows, which has no
comparable executable-bit concept) immediately after copying it, rather
than trusting whatever the copy happened to preserve. This can't undo
something that already happened to an *already-published* release sitting
on disk - only a human `chmod +x`-ing it by hand, or a fresh `xr deploy`,
fixes that - but it does mean every *new* publish from here on produces a
guaranteed-runnable binary regardless of the source file's own permissions
or anything that might act on the deployed files afterward, and also
closes a separate, narrower gap this incident didn't actually hit: a
restrictive build-environment `umask` producing a non-executable binary on
the very first deploy, before any external tool ever gets involved at all.

## `xr new`'s scaffolded `.gitignore` excludes `*.sqlite` but not SQLite's own WAL/SHM sidecar files

**Symptom:** found investigating the same incident's second, separate
failure (the site started, but a cached API call failed with `database
disk image is malformed`). `PRAGMA integrity_check` against a copy of the
live database confirmed real corruption.

**Why:** `larust_orm::pool::connect` enables `PRAGMA journal_mode = WAL`
unconditionally for every SQLite-backed app (see that function's own doc
comment) - a real, load-bearing default, not optional. WAL mode creates
two sidecar files alongside the main database (`database.sqlite-wal`,
`database.sqlite-shm`) that hold pending, not-yet-checkpointed writes, and
only make sense paired with the *exact* main database file that produced
them. `xr new`'s scaffolded `.gitignore` excluded `/database/*.sqlite`
but not either sidecar - a real gap, not a typo: `-wal`/`-shm` are
appended to the *whole* filename as extra suffixes, not swapped in as a
different extension, so a glob matching `*.sqlite` alone was never going
to catch them, on any version of this template. Once both were committed
to git (unnoticed locally - a developer's own machine always sees its own
database paired with its own matching WAL/SHM, self-consistent by
construction), pulling that commit onto the running server overwrote the
*server's* WAL/SHM state with a mismatched snapshot from an entirely
different point in the database's history, corrupting it outright.

**Fix:** the scaffolded `.gitignore` now also excludes `/database/*.sqlite-*`,
catching both sidecar files (and SQLite's older rollback-journal mode's own
`-journal` suffix, for the same reason, if journal mode ever differs from
this framework's own WAL default). This repo's own root `.gitignore`
already had the correct, complete pattern - confirmed directly, this gap
was specific to the per-app template `xr new` generates, not something
that ever affected `demo`/`examples/blog` in this repository itself.

## `cache::remember` discarded a successfully-fetched value if caching it failed

**Symptom:** found investigating the same incident's cache-corruption
failure above, one level deeper: with debug logging on, the real upstream
API call the cache was meant to save a round trip on *succeeded* - real
data, successfully fetched - but the request still failed outright,
surfacing as `failed to load content from the panel API`, a misleading
message given the actual API call never failed at all.

**Why:** `larust_cache::remember`'s old implementation was `let value =
f().await?; put(key, &value, ttl).await?; Ok(value)` - a bare `?` on the
`put` call. Once the local cache database was corrupted, every `put`
failed, and that bare `?` propagated the error and discarded `value`
*after it had already been successfully produced* - turning "the cache
backend is broken" into "the entire feature is unavailable," even though
caching a value that will just be recomputed next time is never itself
essential to correctness. A broken cache should degrade to "no caching,
fetch every time," never to "no data at all."

**Fix:** a `put` failure inside `remember` is now logged
(`tracing::warn!`) rather than propagated, and `remember` still returns
the value `f` already produced regardless. Deliberately asymmetric with
`get`: a `get` failure still propagates exactly as before, since that
function's own doc comment documents a real, separate reason for that (it
needs to surface an actual caller bug - reading a key back as an
incompatible type - not just a broken backend) that this fix doesn't
touch at all. Verified with a real, deterministic regression test - not
by corrupting an actual database, which the real incident already proved
isn't needed to reproduce this: a type whose `Serialize` impl always
errors exercises the identical `put(...).await` failure path a corrupted
database would, and `remember` must still return `Ok` regardless of *why*
`put` failed.

## A `@wire(...)` page's SQLite throughput collapses under rollback-journal mode - it's not WAL, it's the session write

**Symptom:** investigating a 12% `GET /posts` gap against Laravel Rust's
own beta release (see `benchmarks/posts-list-comparison/README.md`),
disabling this framework's `PRAGMA journal_mode = WAL` *should* have
closed the gap if WAL's own reader overhead were the cause - it made
throughput dramatically worse instead (~3x on `demo`'s real `/posts`
page), with the server log full of `sqlx::pool::acquire` "exceeded slow
threshold" warnings. An isolated microbenchmark of the same `SELECT`,
with no HTTP framework or session middleware in the loop at all, had
shown the *opposite* result (rollback-journal ~9.7% faster) - the
isolated version was measuring the wrong thing.

**Why:** `larust-live`'s Wire (Livewire-style reactive component) system
writes `session.insert("__wire_components", ...)` on *every* full-page
GET through an `@wire(...)` mount point, by design - see `state.rs`'s own
doc comment: "stale/orphaned entries are expected on every page view, not
a bug." With `SESSION_DRIVER` defaulting to `"database"`, that single
`session.insert` sets `tower_sessions`' `is_modified` flag, which triggers
a real `INSERT ... ON CONFLICT DO UPDATE` against the `sessions` table -
confirmed directly via `sqlx::query` tracing on a single request, with no
other write anywhere on the same path (CSRF only touches the session on
state-changing methods; locale negotiation only reads). That write goes
through the same `max_connections = 1` SQLite writer pool the app's own
`posts` data lives in. Under WAL, a writer's commit doesn't block
concurrent readers, so this is merely a real but survivable tax (~14x
throughput lost on `demo`'s own `/posts` page, measured). Under
rollback-journal, a writer transaction blocks every reader until it
commits - and since every *request*, not just occasional ones, holds that
single writer connection for a session upsert, the read-only pool starves
outright.

**Fix:** `SESSION_DRIVER` now defaults to `"file"`, not `"database"`, for
freshly scaffolded and converted SQLite apps specifically -
`crates/larust-cli/src/scaffold.rs`'s `config_app_rs` and
`crates/larust-cli/src/convert.rs`'s `convert_config`. MySQL/Postgres keep
the `"database"` default; they have a real concurrent-writer story, not a
single capped SQLite connection. An existing app can opt in the same way
by setting `SESSION_DRIVER=file` in its own `.env` - no code change
needed, since `larust_http::session::resolve_backend` already supported
both drivers; only the *default* was wrong for SQLite. Laravel Rust has
the identical default and schema (confirmed directly: its own
CSRF-protected web router writes a session row on a plain 404), so this
isn't a framework-specific flaw - just one that happened to surface first
here because `demo`'s `/posts` page uses a Wire component. See
`benchmarks/posts-list-comparison/README.md` for the full investigation
and the measured numbers at each step.
