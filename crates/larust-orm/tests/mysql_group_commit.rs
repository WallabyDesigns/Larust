#![cfg(feature = "mysql")]

use larust_core::AppError;
use larust_orm::__insert_model;
use std::{future::Future, sync::Arc, task::Poll, time::Duration};
use tokio::sync::Semaphore;

async fn insert(id: i64, gate: Option<(Arc<Semaphore>, Arc<Semaphore>)>) -> Result<i64, AppError> {
    __insert_model(move |conn| {
        Box::pin(async move {
            if let Some((entered, release)) = gate {
                entered.add_permits(1);
                release.acquire().await.unwrap().forget();
            }
            sqlx::query(
                "INSERT INTO posts (id, user_id, title, content) VALUES (?, 1, 'group', '')",
            )
            .bind(id)
            .execute(conn)
            .await
            .map(|_| id)
            .map_err(|error| AppError::Internal(Box::new(error)))
        })
    })
    .await
}

#[tokio::test]
#[ignore = "requires a disposable MariaDB fixture from servers.py"]
async fn shared_commit_isolates_duplicate_keys_and_waits_for_commit() {
    let url = std::env::var("LARUST_TEST_SERVER_DATABASE_URL").unwrap();
    assert!(url.starts_with("mysql://"));
    larust_orm::connect(&url).await.unwrap();
    assert!(larust_orm::__group_insert_enabled());
    let pool = larust_orm::pool().unwrap();

    let mut held = Vec::new();
    for _ in 0..pool.options().get_max_connections() {
        held.push(pool.acquire().await.unwrap());
    }
    let entered = Arc::new(Semaphore::new(0));
    let release = Arc::new(Semaphore::new(0));
    let mut first = Box::pin(insert(200, None));
    let mut duplicate = Box::pin(insert(1, None));
    let mut last = Box::pin(insert(201, Some((entered.clone(), release.clone()))));
    std::future::poll_fn(|cx| {
        assert!(first.as_mut().poll(cx).is_pending());
        assert!(duplicate.as_mut().poll(cx).is_pending());
        assert!(last.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
    drop(held);
    tokio::select! {
        permit = entered.acquire() => permit.unwrap().forget(),
        result = &mut first => panic!("first insert finished before the final insert entered: {result:?}"),
        result = &mut last => panic!("final insert never entered the shared transaction: {result:?}"),
        _ = tokio::time::sleep(Duration::from_secs(10)) => panic!("group writer did not start the final insert"),
    }

    assert!(tokio::time::timeout(Duration::from_millis(20), &mut first)
        .await
        .is_err());
    let before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM posts WHERE id IN (200, 201)")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(before, 0);
    release.add_permits(1);
    let (first, duplicate, last) = tokio::join!(first, duplicate, last);
    assert_eq!(first.unwrap(), 200);
    assert!(duplicate.is_err());
    assert_eq!(last.unwrap(), 201);
    let committed: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM posts WHERE id IN (200, 201) ORDER BY id")
            .fetch_all(pool)
            .await
            .unwrap();
    assert_eq!(committed, [200, 201]);
    pool.close().await;
}
