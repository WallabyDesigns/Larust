#![cfg(feature = "sqlite")]

use larust_core::AppError;
use larust_orm::sqlite_reads::{rusqlite::Connection, SqliteReadPool};

fn internal(error: larust_orm::sqlite_reads::rusqlite::Error) -> AppError {
    AppError::Internal(Box::new(error))
}

#[tokio::test]
async fn reads_see_commits_and_use_read_only_connections() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.sqlite");
    let writer = Connection::open(&path).unwrap();
    writer
        .execute_batch(
            "PRAGMA journal_mode=WAL;
         CREATE TABLE records (id INTEGER PRIMARY KEY, value TEXT NOT NULL);
         INSERT INTO records VALUES (1, 'before');",
        )
        .unwrap();
    let reads = SqliteReadPool::open(&path, 2).await.unwrap();
    let read = |id| {
        reads.read(move |db| {
            db.prepare_cached("SELECT value FROM records WHERE id = ?1")
                .and_then(|mut stmt| stmt.query_row([id], |row| row.get::<_, String>(0)))
                .map_err(internal)
        })
    };

    assert_eq!(read(1).await.unwrap(), "before");
    writer
        .execute("UPDATE records SET value = ?1 WHERE id = 1", ["after"])
        .unwrap();
    let (left, right) = tokio::join!(read(1), read(1));
    assert_eq!(left.unwrap(), "after");
    assert_eq!(right.unwrap(), "after");

    let err = reads
        .read(|db| db.execute("DELETE FROM records", []).map_err(internal))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("readonly"));
    assert_eq!(read(1).await.unwrap(), "after");
}

#[tokio::test]
async fn opening_requires_an_existing_file_and_a_valid_worker_count() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("missing.sqlite");
    assert!(SqliteReadPool::open(&path, 0).await.is_err());
    assert!(SqliteReadPool::open(&path, 1).await.is_err());
    assert!(!path.exists());
}

#[tokio::test]
async fn a_failed_query_does_not_stop_the_worker() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.sqlite");
    let _writer = Connection::open(&path).unwrap();
    let reads = SqliteReadPool::open(path, 1).await.unwrap();
    assert!(reads
        .read(|db| db
            .execute("SELECT * FROM missing_table", [])
            .map_err(internal))
        .await
        .is_err());
    let value = reads
        .read(|db| {
            db.query_row("SELECT 42", [], |row| row.get::<_, i64>(0))
                .map_err(internal)
        })
        .await
        .unwrap();
    assert_eq!(value, 42);
}

#[tokio::test]
async fn a_read_transaction_cannot_leak_to_the_next_job() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.sqlite");
    let writer = Connection::open(&path).unwrap();
    writer
        .execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE posts (id INTEGER);")
        .unwrap();
    let reads = SqliteReadPool::open(path, 1).await.unwrap();
    reads
        .read(|db| {
            db.execute_batch("BEGIN; SELECT id FROM posts;")
                .map_err(internal)
        })
        .await
        .unwrap();
    writer.execute("INSERT INTO posts VALUES (1)", []).unwrap();
    let count = reads
        .read(|db| {
            db.query_row("SELECT COUNT(*) FROM posts", [], |row| row.get::<_, i64>(0))
                .map_err(internal)
        })
        .await
        .unwrap();
    assert_eq!(count, 1);
}
