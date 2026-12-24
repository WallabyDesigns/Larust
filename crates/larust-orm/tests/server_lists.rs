#![cfg(all(feature = "sqlite", any(feature = "mysql", feature = "postgres")))]

use larust_orm::QueryBuilder;
use sqlx::any::AnyRow;
use sqlx::{FromRow, Row};

#[derive(Debug, PartialEq)]
struct Post {
    id: i64,
    title: String,
    content: String,
}

impl FromRow<'_, AnyRow> for Post {
    fn from_row(row: &AnyRow) -> sqlx::Result<Self> {
        Ok(Self {
            id: row.try_get("id")?,
            title: row.try_get::<String, _>("title")?.to_uppercase(),
            content: row.try_get("content")?,
        })
    }
}

fn posts() -> QueryBuilder<Post> {
    QueryBuilder::new("posts")
        .where_eq("user_id", 1_i64)
        .where_group(|query| query.where_in("id", vec![3_i64, 4, 6]))
        .latest("id")
        .limit(2)
}

#[tokio::test]
#[ignore = "requires a disposable server from the posts benchmark"]
async fn server_lists_match_any_and_keep_pool_overrides() {
    let url = std::env::var("LARUST_TEST_SERVER_DATABASE_URL").unwrap();
    assert!(url.starts_with("postgres://") || url.starts_with("mysql://"));
    larust_orm::connect(&url).await.unwrap();

    let pool = larust_orm::read_pool().unwrap();
    let expected = posts().get_on(pool).await.unwrap();
    assert_eq!(
        expected.iter().map(|post| post.id).collect::<Vec<_>>(),
        [6, 4]
    );
    assert_eq!(expected[0].title, "BENCH POST 5");
    for _ in 0..3 {
        assert_eq!(posts().get().await.unwrap(), expected);
    }

    // Resolve ordinals by name even when model fields and table columns
    // have different orders. Keep the custom decoder's transformation.
    let columns = &["content", "id", "title"];
    let native = posts();
    #[cfg(feature = "mysql")]
    let native = native.__with_mysql_decoder(columns, |row, i| {
        Ok(Post {
            id: row.try_get(i[1])?,
            title: row.try_get::<String, _>(i[2])?.to_uppercase(),
            content: row.try_get(i[0])?,
        })
    });
    #[cfg(feature = "postgres")]
    let native = native.__with_postgres_decoder(columns, |row, i| {
        Ok(Post {
            id: row.try_get(i[1])?,
            title: row.try_get::<String, _>(i[2])?.to_uppercase(),
            content: row.try_get(i[0])?,
        })
    });
    assert_eq!(native.get().await.unwrap(), expected);

    // A model decoding error must return the connection through SQLx.
    let invalid: QueryBuilder<(String,)> = QueryBuilder::new("posts");
    assert!(invalid.get().await.is_err());
    assert_eq!(posts().get().await.unwrap(), expected);
    tokio::time::sleep(std::time::Duration::from_secs(6)).await;
    assert_eq!(posts().get().await.unwrap(), expected);

    let sqlite_dir = tempfile::tempdir().unwrap();
    let path = sqlite_dir.path().join("override.sqlite");
    let url = larust_orm::normalize_sqlite_url(&format!("sqlite://{}?mode=rwc", path.display()));
    let override_pool = sqlx::AnyPool::connect(&url).await.unwrap();
    sqlx::query("CREATE TABLE posts (id INTEGER, user_id INTEGER, title TEXT, content TEXT)")
        .execute(&override_pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO posts VALUES (3, 1, 'scoped', 'sqlite')")
        .execute(&override_pool)
        .await
        .unwrap();
    let override_pool = Box::leak(Box::new(override_pool));
    let scoped =
        larust_orm::with_pool_override(override_pool, larust_orm::Backend::Sqlite, posts().get())
            .await
            .unwrap();
    assert_eq!(scoped.len(), 1);
    assert_eq!(scoped[0].title, "SCOPED");
    override_pool.close().await;

    pool.close().await;
    assert!(posts().get().await.is_err());
}
