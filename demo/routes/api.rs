//! Laravel's `routes/api.php` equivalent - mounted under the configured
//! API prefix (`config/app.rs`'s `api_prefix`, `"/api"` by default) by
//! `main.rs`'s `Router::merge(&app.config().api_prefix, ...)` call, which
//! keeps this router's own top-level middleware (just rate-limiting) and
//! `routes::web`'s (CSRF, among others) fully independent of each other -
//! see `Router::merge`'s own doc comment and `docs/GOTCHAS.md` for why
//! that has to be `.merge`, not `.group`.
//!
//! Deliberately does **not** apply `.middleware(csrf::verify)` the way
//! `routes/web.rs` does - CSRF protects cookie-authenticated browser form
//! submissions specifically, which an API consumer doesn't participate in.
//! Add routes here the same way `routes/web.rs` does, e.g.:
//! `Route::get("/posts", ApiPostController::index)`.
//!
//! Rate-limited (60 requests/minute per caller, keyed by their real IP
//! address) - Laravel's own `throttle:60,1` default. Adjust via
//! `larust_http::throttle::per(max_requests, window)`.
//!
//! `POST /tokens` (`ApiTokenController::store`) issues a bearer token for
//! JSON-posted email/password credentials - Laravel Sanctum's own
//! `POST /api/tokens`/`/sanctum/token` shape. `GET /me` demonstrates the
//! other half: `larust_support::sanctum::ApiAuth<User>` extracts the
//! caller identified by whatever token they send back as
//! `Authorization: Bearer {token}`, rejecting with `401` if it's missing,
//! malformed, expired, or revoked - see `larust-sanctum`'s own crate doc
//! comment for the full mechanism.
//!
//! `Route::get(path, handler)` here is the exact same entry point
//! `routes/web.rs` chains off of - it accepts an inline closure just as
//! readily as a named function/controller method, both being anything that
//! implements axum's `Handler` trait, so a route can stay a one-off closure
//! the way Laravel's `Route::get('/test/{id}', function (Request $request,
//! $id) { ... })` does instead of needing its own named handler.
//!
//! `larust_http::Request` (below) is this stack's `Illuminate\Http\Request` -
//! a thin wrapper over the current request's headers with the same
//! `->header('X-Foo')` / `->headers` shape Laravel devs already know.
//! `{id}` still comes through its own `Path<i64>` parameter rather than
//! `$request->route('id')`: unlike Laravel's untyped route-parameter
//! lookup, `Path<T>` parses `{id}` into `T` (here `i64`) before the closure
//! body even runs, rejecting the request with a 400 if it doesn't parse -
//! no `is_numeric()`/manual-cast check needed inside the handler.
//!
//! `larust_http::locale::negotiate_from_header` is `routes/web.rs`'s
//! session-based `locale::negotiate` for a router with no session at all -
//! it reads the caller's `Accept-Language` header instead, so a message
//! like `ApiTokenController::store`'s credentials-mismatch error still
//! resolves through whatever locale the caller actually asked for.

use larust_http::{Request, Route, Router};
use larust_support::axum::extract::Path;
use larust_support::axum::Json;
use larust_support::sanctum::ApiAuth;
use larust_support::serde_json::json;

use crate::controllers::ApiTokenController;
use crate::models::{Post, User};

pub fn routes() -> Router {
    Route::get(
        "/demo/{id}",
        |request: Request, Path(id): Path<i64>| async move {
            Json(json!({
                "status": 200,
                "headers": request.headers(),
                "id": id,
            }))
        },
    )
    .get("/posts", list_posts)
    .post("/tokens", ApiTokenController::store)
    .get("/me", |ApiAuth(user): ApiAuth<User>| async move {
        Json(json!({
            "id": user.id,
            "name": user.name,
            "email": user.email,
        }))
    })
    .middleware(larust_http::throttle::per_minute(60))
    .middleware(larust_http::axum::middleware::from_fn(
        larust_http::locale::negotiate_from_header,
    ))
}

/// `Post` itself has no `Serialize` impl, so a lean JSON listing needs its
/// own matching shape here - kept local to this benchmark-only route
/// rather than adding `Serialize` to the real `Post` model for it.
#[derive(serde::Serialize)]
struct PostJson {
    id: i64,
    user_id: i64,
    title: String,
    content: String,
}

impl From<Post> for PostJson {
    fn from(post: Post) -> Self {
        Self {
            id: post.id,
            user_id: post.user_id,
            title: post.title,
            content: post.content,
        }
    }
}

async fn list_posts() -> Result<Json<Vec<PostJson>>, larust_support::AppError> {
    let posts = Post::query().get().await?;
    Ok(Json(posts.into_iter().map(PostJson::from).collect()))
}
