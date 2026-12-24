use larust_core::{AppError, Application};
use larust_http::Route;
use larust_support::{Model, axum::Json};
use serde_json::json;

#[derive(Model, sqlx::FromRow, serde::Serialize, Clone)]
#[table("users")]
pub struct User {
    #[primary_key]
    pub id: i64,
    pub name: String,
}

#[derive(Model, sqlx::FromRow, serde::Serialize)]
#[table("posts")]
#[cfg_attr(feature = "native-server-reads", native_server_reads)]
#[belongs_to(User, foreign_key = "user_id")]
pub struct Post {
    #[primary_key]
    pub id: i64,
    pub user_id: i64,
    pub title: String,
    pub content: String,
}

#[derive(serde::Deserialize)]
struct Input {
    user_id: i64,
    title: String,
    content: String,
}

async fn list() -> Result<Json<Vec<Post>>, AppError> {
    Ok(Json(Post::query().get().await?))
}

#[derive(serde::Serialize)]
struct PostWithUser {
    #[serde(flatten)]
    post: Post,
    user: User,
}

async fn with_users() -> Result<Json<Vec<PostWithUser>>, AppError> {
    let posts = Post::query().oldest("id").get().await?;
    let users = Post::load_user(&posts).await?;
    let result: Vec<_> = posts
        .into_iter()
        .map(|post| {
            let user = users[&post.user_id].clone();
            PostWithUser { post, user }
        })
        .collect();
    Ok(Json(result))
}

#[cfg(feature = "read-probe")]
mod probe;

#[cfg(feature = "read-throughput")]
mod throughput;

#[cfg(feature = "head-to-head")]
#[path = "../../shared_json.rs"]
mod shared_json;

#[cfg(feature = "head-to-head")]
async fn borrowed_json() -> Result<impl larust_support::axum::response::IntoResponse, AppError> {
    use larust_support::axum::http::header;
    let bytes = shared_json::response().await?;
    Ok(([(header::CONTENT_TYPE, "application/json")], bytes))
}

async fn create(Json(input): Json<Input>) -> Result<Json<Post>, AppError> {
    Post::create(input.into()).await.map(Json)
}

impl From<Input> for NewPost {
    fn from(input: Input) -> Self {
        Self {
            user_id: input.user_id,
            title: input.title,
            content: input.content,
        }
    }
}

#[cfg(feature = "head-to-head")]
async fn create_batch(Json(inputs): Json<Vec<Input>>) -> Result<Json<Vec<Post>>, AppError> {
    Post::create_many(inputs.into_iter().map(Into::into).collect())
        .await
        .map(Json)
}

#[tokio::main]
async fn main() -> Result<(), AppError> {
    let app = Application::new(|| {
        json!({
            "app_port": std::env::var("APP_PORT").unwrap().parse::<u16>().unwrap(),
            "app_env": "production"
        })
    })?;
    #[cfg(feature = "servers")]
    let db = std::env::var("BENCH_DATABASE")
        .unwrap_or_else(|_| String::from("sqlite://database/database.sqlite"));
    #[cfg(not(feature = "servers"))]
    let db = String::from("sqlite://database/database.sqlite");
    larust_support::orm::connect(&db).await?;
    let routes = Route::get("/api/posts", list)
        .post("/api/posts", create)
        .get("/api/posts-with-users", with_users)
        .get("/api/ping", || async { Json(json!({"ok":true})) });
    let routes = routes.get("/api/page", || async {
        Post::query()
            .where_eq("user_id", 1_i64)
            .oldest("id")
            .paginate(25)
            .await
            .map(Json)
    });
    #[cfg(feature = "read-probe")]
    let routes = routes
        .get("/api/typed", probe::typed)
        .get("/api/deferred", probe::deferred)
        .get("/api/custom", probe::custom)
        .get("/api/generic", probe::generic);
    #[cfg(feature = "read-throughput")]
    let routes = routes
        .get("/api/sqlite-json", throughput::sqlite_json)
        .get("/api/sqlx-orm", throughput::sqlx_orm)
        .get("/api/decoded", throughput::decoded)
        .get("/api/query-json", throughput::query_json)
        .get("/api/lookup", throughput::lookup)
        .get("/api/lookup-decoded", throughput::lookup_decoded)
        .get("/api/lookup-sqlx", throughput::lookup_sqlx)
        .get("/api/first", throughput::first)
        .get("/api/first-sqlx", throughput::first_sqlx)
        .get("/api/exists", throughput::exists)
        .get("/api/exists-sqlx-model", throughput::exists_sqlx_model)
        .get("/api/count", throughput::count)
        .get("/api/count-sqlx", throughput::count_sqlx)
        .get("/api/worker-rows", throughput::worker_rows)
        .get("/api/worker-json", throughput::worker_json)
        .get("/api/worker-borrowed", throughput::worker_borrowed)
        .get("/api/encoded-json", throughput::encoded_json)
        .get("/api/cached-json", throughput::cached_json);
    #[cfg(feature = "head-to-head")]
    let routes = routes
        .get("/api/shared-json", borrowed_json)
        .post("/api/create-returning", create)
        .post("/api/create-batch", create_batch);
    app.router(routes.into_axum_router()).serve().await
}
