use std::collections::BTreeSet;

use astrum_db::{LEDGER, MIGRATIONS, setting};
use futures_util::future::join_all;
use sea_orm::{ConnectionTrait, Database, DbBackend, Statement, Value};

use crate::{TestDatabase, admin_url, template};

async fn count(sql: &str, value: &str) -> i64 {
    let conn = Database::connect(admin_url().expose()).await.unwrap();
    let row = conn
        .query_one_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            sql,
            [Value::from(value)],
        ))
        .await
        .unwrap()
        .unwrap();
    conn.close().await.unwrap();
    row.try_get("", "count").unwrap()
}

async fn oid(test: &TestDatabase) -> i64 {
    count(
        "SELECT oid::bigint AS count FROM pg_database WHERE datname = $1",
        test.url.database(),
    )
    .await
}

async fn templates() -> i64 {
    count(
        "SELECT count(*) AS count FROM pg_database WHERE datname LIKE $1 AND datname NOT LIKE '%tmp%'",
        "astrum_test_template_%",
    )
    .await
}

async fn assert_migrated(db: &astrum_db::Database) {
    let row = db
        .conn()
        .query_one_raw(Statement::from_string(
            DbBackend::Postgres,
            format!("SELECT count(*) AS count FROM \"{LEDGER}\""),
        ))
        .await
        .unwrap()
        .unwrap();
    let applied: i64 = row.try_get("", "count").unwrap();
    assert_eq!(applied, MIGRATIONS.all().unwrap().len() as i64);
    assert!(db.migrate().await.unwrap().is_empty());
}

#[tokio::test]
async fn an_untouched_database_is_cloned_from_the_template() {
    let test = TestDatabase::create().await;
    let created = oid(&test).await;

    let db = test.migrated().await;

    assert_ne!(oid(&test).await, created);
    assert_eq!(
        count(
            "SELECT count(*) AS count FROM pg_database WHERE datname = $1",
            template::name()
        )
        .await,
        1
    );
    assert_migrated(&db).await;

    let cloned = oid(&test).await;
    let again = test.migrated().await;
    assert_eq!(oid(&test).await, cloned);
    db.ping().await.unwrap();
    assert_migrated(&again).await;
}

#[tokio::test]
async fn a_database_connected_before_migrated_is_migrated_in_place() {
    let test = TestDatabase::create().await;
    let created = oid(&test).await;
    let early = test.connect().await;

    let db = test.migrated().await;

    assert_eq!(oid(&test).await, created);
    early.ping().await.unwrap();
    assert_migrated(&db).await;
}

#[tokio::test]
async fn concurrent_starts_share_one_template_and_get_their_own_databases() {
    let before = templates().await;

    let started = join_all((0..8).map(|_| async {
        let test = TestDatabase::create().await;
        let db = test.migrated().await;
        (test, db)
    }))
    .await;

    for (index, (_, db)) in started.iter().enumerate() {
        setting::put(db.conn(), "probe", &index).await.unwrap();
    }
    for (index, (_, db)) in started.iter().enumerate() {
        assert_eq!(
            setting::get::<usize>(db.conn(), "probe").await.unwrap(),
            Some(index)
        );
    }
    let names: BTreeSet<&str> = started
        .iter()
        .map(|(test, _)| test.url.database())
        .collect();
    assert_eq!(names.len(), started.len());

    let after = templates().await;
    assert!(
        (1..=before + 1).contains(&after),
        "templates before {before}, after {after}"
    );
}
