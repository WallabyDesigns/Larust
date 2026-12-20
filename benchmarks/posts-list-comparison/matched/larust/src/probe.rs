use super::{AppError, Json, Post};
use sqlx::{AnyPool, SqlitePool, any::AnyPoolOptions, sqlite::SqliteConnectOptions};
use tokio::sync::OnceCell;

const URL: &str = "sqlite://database/database.sqlite?mode=ro";
static TYPED: OnceCell<SqlitePool> = OnceCell::const_new();
static GENERIC: OnceCell<AnyPool> = OnceCell::const_new();

pub(super) fn readers() -> u32 {
    std::env::var("PROBE_READERS").unwrap().parse().unwrap()
}

pub async fn typed() -> Result<Json<Vec<Post>>, AppError> {
    Ok(Json(Post::query().get_sqlite_fast().await?))
}

pub async fn generic() -> Result<Json<Vec<Post>>, AppError> {
    let pool = GENERIC
        .get_or_init(|| async {
            AnyPoolOptions::new()
                .max_connections(readers())
                .connect(URL)
                .await
                .unwrap()
        })
        .await;
    Ok(Json(Post::query().get_on(pool).await?))
}

pub(super) async fn typed_pool() -> &'static SqlitePool {
    TYPED
        .get_or_init(|| async {
            let buffer = std::env::var("PROBE_BUFFER").unwrap().parse().unwrap();
            let opts = URL
                .parse::<SqliteConnectOptions>()
                .unwrap()
                .row_buffer_size(buffer);
            sqlx::sqlite::SqlitePoolOptions::new()
                .max_connections(readers())
                .connect_with(opts)
                .await
                .unwrap()
        })
        .await
}

pub async fn custom() -> Result<Json<Vec<Post>>, AppError> {
    sqlx::query_as::<_, Post>("SELECT * FROM posts")
        .fetch_all(typed_pool().await)
        .await
        .map(Json)
        .map_err(|e| AppError::Internal(Box::new(e)))
}

pub async fn deferred() -> Result<Json<Vec<Post>>, AppError> {
    use sqlx::FromRow;
    sqlx::query("SELECT * FROM posts")
        .fetch_all(typed_pool().await)
        .await
        .and_then(|rows| rows.iter().map(Post::from_row).collect())
        .map(Json)
        .map_err(|e| AppError::Internal(Box::new(e)))
}
