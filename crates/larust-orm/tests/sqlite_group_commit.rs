#![cfg(feature = "sqlite")]

use larust_core::AppError;
use larust_orm::{__insert_model, Backend};
use std::sync::Arc;
use tokio::sync::Semaphore;

async fn insert(name: &'static str) -> Result<i64, AppError> {
    __insert_model(move |conn| {
        Box::pin(async move {
            sqlx::query_scalar("INSERT INTO items(name) VALUES (?) RETURNING id")
                .bind(name)
                .fetch_all(conn)
                .await
                .map(|rows| rows[0])
                .map_err(|error| AppError::Internal(Box::new(error)))
        })
    })
    .await
}

async fn queue_inserts(names: [&'static str; 3]) -> Vec<Result<i64, AppError>> {
    let pool = larust_orm::pool().unwrap();
    let held = pool.acquire().await.unwrap();
    // Poll all operations to their reply wait before returning the writer.
    let mut jobs = names.map(|name| Box::pin(insert(name)));
    for job in &mut jobs {
        std::future::poll_fn(|cx| {
            use std::future::Future;
            assert!(job.as_mut().poll(cx).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
    }
    drop(held);
    let [first, second, third] = jobs;
    let (first, second, third) = tokio::join!(first, second, third);
    vec![first, second, third]
}

#[tokio::test]
async fn group_commit_isolates_insert_errors_and_waits_for_commit() {
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("DB_SQLITE_GROUP_COMMIT", "true");
    larust_orm::connect(&format!("sqlite://{}/test.sqlite", dir.path().display()))
        .await
        .unwrap();
    let pool = larust_orm::pool().unwrap();
    sqlx::raw_sql(
        "CREATE TABLE items(id INTEGER PRIMARY KEY, name TEXT UNIQUE);
         CREATE TRIGGER abort_group BEFORE INSERT ON items WHEN NEW.name = 'rollback'
         BEGIN SELECT RAISE(ROLLBACK, 'transaction aborted'); END;",
    )
    .execute(pool)
    .await
    .unwrap();
    assert!(insert("already-used").await.is_ok());
    let results = queue_inserts(["first", "already-used", "second"]).await;
    assert!(results[0].is_ok() && results[1].is_err() && results[2].is_ok());
    let bad = queue_inserts(["lost", "rollback", "not-attempted"]).await;
    assert!(bad.iter().all(Result::is_err));
    assert!(insert("recovered").await.is_ok());
    let visible: Vec<String> = sqlx::query_scalar("SELECT name FROM items ORDER BY id")
        .fetch_all(larust_orm::read_pool().unwrap())
        .await
        .unwrap();
    assert_eq!(visible, ["already-used", "first", "second", "recovered"]);

    let ready = Arc::new(Semaphore::new(0));
    let allow = Arc::new(Semaphore::new(0));
    let held = pool.acquire().await.unwrap();
    let mut first = Box::pin(insert("waits-for-commit"));
    let mut second = Box::pin(__insert_model({
        let ready = ready.clone();
        let allow = allow.clone();
        move |conn| {
            Box::pin(async move {
                ready.add_permits(1);
                allow.acquire().await.unwrap().forget();
                sqlx::query("INSERT INTO items(name) VALUES ('second-commit')")
                    .execute(conn)
                    .await
                    .map(|_| ())
                    .map_err(|error| AppError::Internal(Box::new(error)))
            })
        }
    }));
    std::future::poll_fn(|cx| {
        use std::future::Future;
        assert!(first.as_mut().poll(cx).is_pending());
        assert!(second.as_mut().poll(cx).is_pending());
        std::task::Poll::Ready(())
    })
    .await;
    drop(held);
    ready.acquire().await.unwrap().forget();
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(20), &mut first)
            .await
            .is_err()
    );
    let seen: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM items WHERE name = 'waits-for-commit'")
            .fetch_one(larust_orm::read_pool().unwrap())
            .await
            .unwrap();
    assert_eq!(seen, 0);
    allow.add_permits(1);
    first.await.unwrap();
    second.await.unwrap();

    let scoped = Box::leak(Box::new(
        sqlx::any::AnyPoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap(),
    ));
    sqlx::query("CREATE TABLE items(id INTEGER PRIMARY KEY, name TEXT UNIQUE)")
        .execute(&*scoped)
        .await
        .unwrap();
    assert_eq!(
        larust_orm::with_pool_override(scoped, Backend::Sqlite, insert("scoped"))
            .await
            .unwrap(),
        1,
    );
    let seen: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM items WHERE name = 'scoped'")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(seen, 0);
    scoped.close().await;
    larust_orm::read_pool().unwrap().close().await;
    pool.close().await;
}
