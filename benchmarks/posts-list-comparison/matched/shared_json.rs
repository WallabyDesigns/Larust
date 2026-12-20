use larust_orm::sqlite_reads::{SqliteReadPool, rusqlite};
use serde::Serialize;
use serde::ser::{SerializeSeq, Serializer};
use tokio::sync::OnceCell;

static READERS: OnceCell<SqliteReadPool> = OnceCell::const_new();

pub async fn response() -> Result<Vec<u8>, larust_core::AppError> {
    let readers = READERS
        .get_or_try_init(|| SqliteReadPool::open("database/database.sqlite", 5))
        .await?;
    readers.read(serialize).await
}

fn internal(error: impl std::error::Error + Send + Sync + 'static) -> larust_core::AppError {
    larust_core::AppError::Internal(Box::new(error))
}

fn serialize(conn: &rusqlite::Connection) -> Result<Vec<u8>, larust_core::AppError> {
    #[derive(Serialize)]
    struct Post<'row> {
        id: i64,
        user_id: i64,
        title: &'row str,
        content: &'row str,
    }

    let mut statement = conn
        .prepare_cached("SELECT id, user_id, title, content FROM posts ORDER BY id LIMIT 101")
        .map_err(internal)?;
    let mut rows = statement.query([]).map_err(internal)?;
    let mut output = Vec::new();
    let mut serializer = serde_json::Serializer::new(&mut output);
    let mut list = (&mut serializer).serialize_seq(None).map_err(internal)?;
    while let Some(row) = rows.next().map_err(internal)? {
        let title = row.get_ref(2).map_err(internal)?;
        let content = row.get_ref(3).map_err(internal)?;
        list.serialize_element(&Post {
            id: row.get(0).map_err(internal)?,
            user_id: row.get(1).map_err(internal)?,
            title: title.as_str().map_err(internal)?,
            content: content.as_str().map_err(internal)?,
        })
        .map_err(internal)?;
    }
    list.end().map_err(internal)?;
    Ok(output)
}
