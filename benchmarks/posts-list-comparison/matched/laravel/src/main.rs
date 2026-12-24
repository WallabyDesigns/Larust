use laravel::axum::Json;
use laravel::config::database::ConnectionConfig;
use laravel::model::{BelongsTo, create, model};
use laravel::prelude::*;
use serde_json::json;

#[cfg(feature = "head-to-head")]
#[path = "../../shared_json.rs"]
mod shared_json;

#[model]
pub struct User {
    pub id: i64,
    pub name: String,
}

#[model]
pub struct Post {
    pub id: i64,
    pub user_id: i64,
    pub title: String,
    pub content: String,
    #[belongs_to]
    pub user: BelongsTo<User>,
}

#[derive(serde::Deserialize)]
struct Input {
    user_id: i64,
    title: String,
    content: String,
}

async fn list() -> laravel::Result<Json<Vec<Post>>> {
    Ok(Json(Post::query().get().await?))
}

async fn with_users() -> laravel::Result<Json<Vec<Post>>> {
    Ok(Json(
        Post::query()
            .order_by(Post::id.asc())
            .with(Post::user)
            .get()
            .await?,
    ))
}

async fn page() -> laravel::Result<Json<Vec<Post>>> {
    Ok(Json(
        Post::query()
            .filter(Post::user_id.eq(1))
            .order_by(Post::id.asc())
            .limit(25)
            .get()
            .await?,
    ))
}

async fn insert(Json(input): Json<Input>) -> laravel::Result<Json<Post>> {
    Ok(Json(
        create!(Post {
            user_id: input.user_id,
            title: input.title,
            content: input.content,
        })
        .await?,
    ))
}

#[cfg(feature = "head-to-head")]
async fn borrowed_json() -> Response {
    use laravel::axum::{body::Body, http::header};
    match shared_json::response().await {
        Ok(bytes) => {
            let mut response = laravel::axum::http::Response::new(Body::from(bytes));
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                header::HeaderValue::from_static("application/json"),
            );
            Response::from_http(response)
        }
        Err(_) => ().with_status(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

#[cfg(feature = "head-to-head")]
async fn lookup() -> laravel::Result<Json<Vec<Post>>> {
    Ok(Json(
        Post::query().filter(Post::id.eq(1)).limit(1).get().await?,
    ))
}

#[cfg(feature = "head-to-head")]
async fn first() -> laravel::Result<Json<Vec<Post>>> {
    let post = Post::find(1).await?;
    Ok(Json(post.into_iter().collect()))
}

#[cfg(feature = "head-to-head")]
async fn exists() -> laravel::Result<Json<bool>> {
    Ok(Json(Post::query().filter(Post::id.eq(1)).exists().await?))
}

#[cfg(feature = "head-to-head")]
async fn count() -> laravel::Result<Json<i64>> {
    Ok(Json(Post::query().count().await? as i64))
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let port = std::env::var("APP_PORT").unwrap().parse::<u16>().unwrap();
    Application::configure()
        .with_config(|config, _| {
            #[cfg(feature = "servers")]
            let url = std::env::var("BENCH_DATABASE")
                .unwrap_or_else(|_| String::from("sqlite://database/database.sqlite"));
            #[cfg(not(feature = "servers"))]
            let url = "sqlite://database/database.sqlite";
            let name = url.split_once(':').unwrap().0;
            config.database.default = name.into();
            let mut db = ConnectionConfig::new(url.to_string());
            if let Ok(limit) = std::env::var("BENCH_CONNECTIONS") {
                db.max_connections = limit.parse().unwrap();
            }
            config.database.add_connection(name, db);
        })
        .with_routing(|routing, _| {
            routing.api(|route| {
                route.get("/posts", list);
                route.get("/page", page);
                route.get("/posts-with-users", with_users);
                route.post("/posts", insert);
                route.get("/ping", async || Json(json!({"ok":true})));
                #[cfg(feature = "head-to-head")]
                {
                    route.get("/shared-json", borrowed_json);
                    route.get("/lookup", lookup);
                    route.get("/first", first);
                    route.get("/exists", exists);
                    route.get("/count", count);
                }
            });
        })
        .create()
        .serve(("127.0.0.1", port))
        .await
}
