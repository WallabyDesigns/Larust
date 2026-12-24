#![cfg(feature = "sqlite")]

use larust_orm::{with_pool_override, Backend, Op, QueryBuilder};
use sqlx::any::AnyPoolOptions;
use sqlx::{Column, Row, TypeInfo, Value, ValueRef};

#[derive(sqlx::FromRow, Debug, PartialEq)]
struct Item {
    id: i64,
    name: String,
}

fn query() -> QueryBuilder<Item> {
    QueryBuilder::new("items")
        .__with_soft_delete_column("deleted_at")
        .where_group(|q| {
            q.where_eq("name", "x' OR 1=1")
                .or_where_eq("name", "normal")
        })
        .where_in("flag", vec![true])
        .where_in_query(
            "id",
            "id",
            QueryBuilder::<Item>::new("items").where_op("id", Op::Gt, 1i64),
        )
        .oldest("id")
}

struct Undecodable;

impl<'r> sqlx::FromRow<'r, sqlx::any::AnyRow> for Undecodable {
    fn from_row(_: &'r sqlx::any::AnyRow) -> Result<Self, sqlx::Error> {
        panic!("an existence check must not decode a model");
    }
}

#[tokio::test]
async fn default_reads_preserve_results_and_scoped_connections() {
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("DB_SQLITE_READERS", "2");
    larust_orm::connect(&format!("sqlite://{}/db.sqlite", dir.path().display()))
        .await
        .unwrap();
    let readers = larust_orm::read_pool().unwrap();
    assert_eq!(readers.options().get_max_connections(), 2);
    let writer = larust_orm::pool().unwrap();
    assert_eq!(writer.options().get_max_connections(), 1);
    sqlx::raw_sql(
        "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT, flag INTEGER, deleted_at INTEGER);
        WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<300)
        INSERT INTO items SELECT i, 'normal', 1, NULL FROM n;
        UPDATE items SET deleted_at=42 WHERE id=2;
        UPDATE items SET name='x'' OR 1=1' WHERE id=3;
        UPDATE items SET flag=0 WHERE id=4;",
    )
    .execute(writer)
    .await
    .unwrap();
    let expected = query().get_on(readers).await.unwrap();
    assert_eq!(expected.len(), 297);
    assert_eq!(expected[0].id, 3);
    assert_eq!(query().get().await.unwrap(), expected);
    struct RawName(sqlx::any::AnyValue);
    impl<'r> sqlx::FromRow<'r, sqlx::any::AnyRow> for RawName {
        fn from_row(row: &'r sqlx::any::AnyRow) -> Result<Self, sqlx::Error> {
            Ok(Self(ValueRef::to_owned(&row.try_get_raw("name")?)))
        }
    }
    let read_name =
        |name: &RawName| <String as sqlx::Decode<sqlx::Any>>::decode(name.0.as_ref()).unwrap();
    let names = QueryBuilder::<RawName>::new("items")
        .oldest("id")
        .limit(4)
        .get()
        .await
        .unwrap();
    assert_eq!(read_name(&names[2]), "x' OR 1=1");
    assert_eq!(read_name(&names[3]), "normal");
    assert_eq!(query().get_sqlite_fast().await.unwrap(), expected);
    assert_eq!(query().paginate(25).await.unwrap(), expected[..25]);
    assert_eq!(query().count().await.unwrap(), 297);
    assert_eq!(query().limit(1).count().await.unwrap(), 297);
    assert_eq!(query().count_on(readers).await.unwrap(), 297);
    assert_eq!(query().where_eq("id", -1_i64).count().await.unwrap(), 0);
    assert_eq!(query().first().await.unwrap().unwrap(), expected[0]);
    assert_eq!(
        query().limit(0).first().await.unwrap(),
        query().first_on(readers).await.unwrap()
    );
    assert!(query().limit(0).exists().await.unwrap());
    assert!(!query().where_eq("id", -1_i64).exists().await.unwrap());
    assert!(query()
        .where_eq("id", -1_i64)
        .first()
        .await
        .unwrap()
        .is_none());
    assert!(!query().where_eq("id", 2_i64).exists().await.unwrap());
    assert!(QueryBuilder::<Undecodable>::new("items")
        .exists()
        .await
        .unwrap());

    let decode = |row: &larust_orm::sqlite_reads::rusqlite::Row<'_>| {
        Ok(Item {
            id: row.get("id")?,
            name: row.get("name")?,
        })
    };
    assert_eq!(query().get_sqlite_decoded(decode).await.unwrap(), expected);
    assert_eq!(
        query().first_sqlite_decoded(decode).await.unwrap().as_ref(),
        expected.first()
    );
    let project = move |row: &larust_orm::sqlite_reads::rusqlite::Row<'_>,
                        json: &mut larust_orm::sqlite_reads::JsonArray| {
        let item = decode(row).map_err(|error| larust_core::AppError::Internal(Box::new(error)))?;
        json.push(&(item.id, item.name))
    };
    let encoded = query()
        .limit(2)
        .get_sqlite_json(project)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<Vec<(i64, String)>>(&encoded).unwrap(),
        expected[..2]
            .iter()
            .map(|i| (i.id, i.name.clone()))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        query()
            .limit(0)
            .get_sqlite_json(project)
            .await
            .unwrap()
            .unwrap(),
        b"[]"
    );
    assert!(query().get_sqlite_json(project).await.is_err());
    assert!(query().limit(-1).get_sqlite_json(project).await.is_err());
    assert!(query()
        .where_eq("id", -1_i64)
        .first_sqlite_decoded(decode)
        .await
        .unwrap()
        .is_none());

    sqlx::raw_sql(
        "CREATE TABLE mixed (id INT4, title TEXT, payload BLOB, score REAL);
         INSERT INTO mixed VALUES (7, 'a', X'0102', 1.5), (8, NULL, X'', 2.5);
         CREATE VIEW mixed_view AS
         SELECT id + 10 AS id, title, payload, score FROM mixed;",
    )
    .execute(writer)
    .await
    .unwrap();

    #[derive(Debug, PartialEq)]
    struct Mixed(i64, Option<String>, Vec<u8>, f64, String);

    impl<'r> sqlx::FromRow<'r, sqlx::any::AnyRow> for Mixed {
        fn from_row(row: &'r sqlx::any::AnyRow) -> Result<Self, sqlx::Error> {
            Ok(Self(
                row.try_get("id")?,
                row.try_get("title")?,
                row.try_get("payload")?,
                row.try_get("score")?,
                row.column(0).type_info().name().to_owned(),
            ))
        }
    }

    for table in ["mixed", "mixed_view"] {
        let select = || QueryBuilder::<Mixed>::new(table).oldest("id");
        assert_eq!(
            select().first().await.unwrap(),
            select().first_on(readers).await.unwrap()
        );
        assert_eq!(
            select().get().await.unwrap(),
            select().get_on(readers).await.unwrap()
        );
        assert!(select()
            .where_eq("id", -1_i64)
            .get()
            .await
            .unwrap()
            .is_empty());
    }
    sqlx::query("UPDATE mixed SET title = 'committed' WHERE id = 7")
        .execute(writer)
        .await
        .unwrap();
    let updated = QueryBuilder::<Mixed>::new("mixed")
        .oldest("id")
        .get()
        .await
        .unwrap();
    assert_eq!(updated[0].1.as_deref(), Some("committed"));
    sqlx::query("UPDATE mixed SET payload = zeroblob(1048577) WHERE id = 7")
        .execute(writer)
        .await
        .unwrap();
    let select = || QueryBuilder::<Mixed>::new("mixed").oldest("id");
    assert_eq!(
        select().get().await.unwrap(),
        select().get_on(readers).await.unwrap()
    );

    let isolated = Box::leak(Box::new(
        AnyPoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap(),
    ));
    sqlx::raw_sql(
        "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT, flag INTEGER, deleted_at INTEGER);
        INSERT INTO items VALUES (42, 'normal', 1, NULL);",
    )
    .execute(&*isolated)
    .await
    .unwrap();
    with_pool_override(isolated, Backend::Sqlite, async {
        assert_eq!(query().get().await.unwrap()[0].id, 42);
        assert_eq!(query().count().await.unwrap(), 1);
        assert_eq!(query().first().await.unwrap().unwrap().id, 42);
        assert!(query().where_eq("id", 42_i64).exists().await.unwrap());
        assert!(!query().where_eq("id", 3_i64).exists().await.unwrap());
        assert!(QueryBuilder::<Undecodable>::new("items")
            .exists()
            .await
            .unwrap());
        assert_eq!(
            query()
                .get_sqlite_decoded(|_| panic!("a scoped pool must keep its decoder"))
                .await
                .unwrap()[0]
                .id,
            42
        );
        assert!(query()
            .limit(2)
            .get_sqlite_json(project)
            .await
            .unwrap()
            .is_none());
        assert_eq!(query().get_sqlite_fast().await.unwrap().len(), 1);
        assert_eq!(query().get_on(readers).await.unwrap(), expected);
    })
    .await;
    assert_eq!(query().get().await.unwrap(), expected);
    sqlx::query("UPDATE items SET deleted_at = 42 WHERE id = 3")
        .execute(writer)
        .await
        .unwrap();
    assert_eq!(query().count().await.unwrap(), 296);
    assert_eq!(query().first().await.unwrap().unwrap().id, 5);
    assert!(!query().where_eq("id", 3_i64).exists().await.unwrap());
    isolated.close().await;
}
