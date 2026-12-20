use super::{AppError, Json, Post};
use larust_support::axum::{body::Bytes, http::header};
use larust_support::orm::sqlite_reads::{
    SqliteReadPool,
    rusqlite::{self, Connection},
};
use serde::Serialize;
use serde::ser::{SerializeSeq, Serializer};
use tokio::sync::OnceCell;

const LIST_SQL: &str = "SELECT id, user_id, title, content FROM posts ORDER BY id";
const JSON_SQL: &str = "SELECT json_group_array(json_object(
    'id', id, 'user_id', user_id, 'title', title, 'content', content))
    FROM (SELECT id, user_id, title, content FROM posts ORDER BY id)";

type JsonBytes = ([(header::HeaderName, &'static str); 1], Bytes);
type QueryResult<T> = Result<T, AppError>;

fn json(bytes: impl Into<Bytes>) -> JsonBytes {
    ([(header::CONTENT_TYPE, "application/json")], bytes.into())
}

fn internal(error: impl std::error::Error + Send + Sync + 'static) -> AppError {
    AppError::Internal(Box::new(error))
}

pub async fn sqlite_json() -> QueryResult<JsonBytes> {
    let output: String = sqlx::query_scalar(JSON_SQL)
        .fetch_one(super::probe::typed_pool().await)
        .await
        .map_err(internal)?;
    Ok(json(output))
}

pub async fn sqlx_orm() -> QueryResult<Json<Vec<Post>>> {
    let posts = Post::query()
        .get_on(larust_support::orm::read_pool()?)
        .await?;
    Ok(Json(posts))
}

fn decode_post(row: &rusqlite::Row<'_>) -> rusqlite::Result<Post> {
    Ok(Post {
        id: row.get("id")?,
        user_id: row.get("user_id")?,
        title: row.get("title")?,
        content: row.get("content")?,
    })
}

pub async fn decoded() -> QueryResult<Json<Vec<Post>>> {
    Post::query()
        .get_sqlite_decoded(decode_post)
        .await
        .map(Json)
}

pub async fn lookup() -> QueryResult<Json<Vec<Post>>> {
    Post::query()
        .where_eq("id", 1_i64)
        .limit(1)
        .get()
        .await
        .map(Json)
}

pub async fn lookup_decoded() -> QueryResult<Json<Vec<Post>>> {
    let post = Post::query()
        .where_eq("id", 1_i64)
        .first_sqlite_decoded(decode_post)
        .await?;
    Ok(Json(post.into_iter().collect()))
}

pub async fn lookup_sqlx() -> QueryResult<Json<Vec<Post>>> {
    Post::query()
        .where_eq("id", 1_i64)
        .limit(1)
        .get_on(larust_support::orm::read_pool()?)
        .await
        .map(Json)
}

pub async fn first() -> QueryResult<Json<Vec<Post>>> {
    Ok(Json(Post::find(1).await?.into_iter().collect()))
}

pub async fn first_sqlx() -> QueryResult<Json<Vec<Post>>> {
    let post = Post::query()
        .where_eq("id", 1_i64)
        .first_on(larust_support::orm::read_pool()?)
        .await?;
    Ok(Json(post.into_iter().collect()))
}

pub async fn exists() -> QueryResult<Json<bool>> {
    Post::query().where_eq("id", 1_i64).exists().await.map(Json)
}

pub async fn exists_sqlx_model() -> QueryResult<Json<bool>> {
    let post = Post::query()
        .where_eq("id", 1_i64)
        .first_on(larust_support::orm::read_pool()?)
        .await?;
    Ok(Json(post.is_some()))
}

pub async fn count() -> QueryResult<Json<i64>> {
    Post::query().count().await.map(Json)
}

pub async fn count_sqlx() -> QueryResult<Json<i64>> {
    Post::query()
        .count_on(larust_support::orm::read_pool()?)
        .await
        .map(Json)
}

pub async fn query_json() -> QueryResult<JsonBytes> {
    #[derive(Serialize)]
    struct Projection<'row> {
        id: i64,
        user_id: i64,
        title: &'row str,
        content: &'row str,
    }

    let query = Post::query().oldest("id").limit(101);
    if let Some(bytes) = query
        .get_sqlite_json(|row, json| {
            let post = Projection {
                id: row.get(0).map_err(internal)?,
                user_id: row.get(1).map_err(internal)?,
                title: row
                    .get_ref(2)
                    .map_err(internal)?
                    .as_str()
                    .map_err(internal)?,
                content: row
                    .get_ref(3)
                    .map_err(internal)?
                    .as_str()
                    .map_err(internal)?,
            };
            json.push(&post)
        })
        .await?
    {
        return Ok(json(bytes));
    }
    serde_json::to_vec(&query.get().await?)
        .map(json)
        .map_err(internal)
}

// Deliberately immutable benchmark control. Used only in read-only trials.
static MODELS: OnceCell<Vec<Post>> = OnceCell::const_new();
static SNAPSHOT: OnceCell<Bytes> = OnceCell::const_new();

pub async fn encoded_json() -> QueryResult<JsonBytes> {
    let posts = MODELS.get_or_try_init(|| Post::query().get()).await?;
    serde_json::to_vec(posts).map(json).map_err(internal)
}

pub async fn cached_json() -> QueryResult<JsonBytes> {
    let bytes = SNAPSHOT
        .get_or_try_init(|| async {
            let posts = Post::query().get().await?;
            serde_json::to_vec(&posts)
                .map(Bytes::from)
                .map_err(internal)
        })
        .await?;
    Ok(json(bytes.clone()))
}

static WORKERS: OnceCell<SqliteReadPool> = OnceCell::const_new();

async fn workers() -> QueryResult<&'static SqliteReadPool> {
    WORKERS
        .get_or_try_init(|| {
            SqliteReadPool::open("database/database.sqlite", super::probe::readers() as usize)
        })
        .await
}

fn read_rows(conn: &Connection) -> QueryResult<Vec<Post>> {
    let mut statement = conn.prepare_cached(LIST_SQL).map_err(internal)?;
    let rows = statement
        .query_map([], |row| {
            Ok(Post {
                id: row.get(0)?,
                user_id: row.get(1)?,
                title: row.get(2)?,
                content: row.get(3)?,
            })
        })
        .map_err(internal)?;
    rows.collect::<rusqlite::Result<_>>().map_err(internal)
}

fn serialize_rows(conn: &Connection) -> QueryResult<Vec<u8>> {
    #[derive(Serialize)]
    struct Row<'a> {
        id: i64,
        user_id: i64,
        title: &'a str,
        content: &'a str,
    }

    let mut statement = conn.prepare_cached(LIST_SQL).map_err(internal)?;
    let mut rows = statement.query([]).map_err(internal)?;
    let mut output = Vec::new();
    let mut serializer = serde_json::Serializer::new(&mut output);
    let mut list = (&mut serializer).serialize_seq(None).map_err(internal)?;
    while let Some(row) = rows.next().map_err(internal)? {
        // Serialize before stepping SQLite to the next row. Both strings
        // borrow the SQLite result for the current row.
        let post = Row {
            id: row.get(0).map_err(internal)?,
            user_id: row.get(1).map_err(internal)?,
            title: row
                .get_ref(2)
                .map_err(internal)?
                .as_str()
                .map_err(internal)?,
            content: row
                .get_ref(3)
                .map_err(internal)?
                .as_str()
                .map_err(internal)?,
        };
        list.serialize_element(&post).map_err(internal)?;
    }
    list.end().map_err(internal)?;
    Ok(output)
}

pub async fn worker_rows() -> QueryResult<Json<Vec<Post>>> {
    workers().await?.read(read_rows).await.map(Json)
}

pub async fn worker_json() -> QueryResult<JsonBytes> {
    workers()
        .await?
        .read(|conn| {
            conn.prepare_cached(JSON_SQL)
                .and_then(|mut statement| statement.query_row([], |row| row.get::<_, String>(0)))
                .map_err(internal)
        })
        .await
        .map(json)
}

pub async fn worker_borrowed() -> QueryResult<JsonBytes> {
    workers().await?.read(serialize_rows).await.map(json)
}
