use super::{drop_index_if_exists, ensure_index, index_exists};

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn sqlite_ddl_guard_rejects_an_index_owned_by_another_table() {
    use sea_orm::{ConnectionTrait, Database};

    let db = Database::connect("sqlite::memory:").await.unwrap();
    for table in ["items", "archive"] {
        db.execute_unprepared(&format!("CREATE TABLE {table} (id INTEGER)"))
            .await
            .unwrap();
    }
    ensure_index(&db, "archive", "item_id", &["id"], false)
        .await
        .unwrap();
    assert!(
        ensure_index(&db, "items", "item_id", &["id"], true)
            .await
            .is_err()
    );
    assert!(index_exists(&db, "archive", "item_id").await.unwrap());
    assert!(!index_exists(&db, "items", "item_id").await.unwrap());
    db.execute_unprepared("CREATE TEMP TABLE history (id INTEGER)")
        .await
        .unwrap();
    db.execute_unprepared("CREATE INDEX temp.item_id ON history (id)")
        .await
        .unwrap();
    drop_index_if_exists(&db, "archive", "item_id")
        .await
        .unwrap();
    ensure_index(&db, "items", "item_id", &["id"], true)
        .await
        .unwrap();
    assert!(index_exists(&db, "ITEMS", "ITEM_ID").await.unwrap());
}

#[cfg(feature = "seaorm-postgres")]
#[tokio::test]
#[ignore = "requires KXED_TEST_AUTH_DATABASE_URL for PostgreSQL"]
async fn postgres_drop_preserves_a_temporary_index_with_the_same_name() {
    use sea_orm::{ConnectionTrait, Database, DbBackend, SqlErr, TransactionTrait};

    let url = std::env::var("KXED_TEST_AUTH_DATABASE_URL").unwrap();
    let db = Database::connect(url).await.unwrap();
    assert_eq!(db.get_database_backend(), DbBackend::Postgres);
    let tx = db.begin().await.unwrap();
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let table = format!("guard_{seed:x}");
    let index = format!("{table}_key");
    tx.execute_unprepared(&format!("CREATE TABLE {table} (id int)"))
        .await
        .unwrap();
    ensure_index(&tx, &table, &index, &["id"], false)
        .await
        .unwrap();
    tx.execute_unprepared("CREATE TEMP TABLE shadow (id int)")
        .await
        .unwrap();
    tx.execute_unprepared(&format!("CREATE UNIQUE INDEX {index} ON shadow (id)"))
        .await
        .unwrap();
    assert!(drop_index_if_exists(&tx, &table, &index).await.unwrap());
    assert!(!index_exists(&tx, &table, &index).await.unwrap());
    let duplicate = tx
        .execute_unprepared("INSERT INTO shadow VALUES (1), (1)")
        .await
        .unwrap_err();
    assert!(matches!(
        duplicate.sql_err(),
        Some(SqlErr::UniqueConstraintViolation(_))
    ));
    tx.rollback().await.unwrap();
    db.close().await.unwrap();
}

async fn verify_shadow(db: sea_orm::DatabaseConnection) {
    use sea_orm::{ConnectionTrait, TransactionTrait};

    let tx = db.begin().await.unwrap();
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let table = format!("guard_{seed:x}");
    let index = format!("{table}_key");
    for sql in [
        format!("CREATE TABLE {table} (id int)"),
        format!("CREATE TEMP TABLE {table} (id int)"),
        format!("INSERT INTO {table} VALUES (1), (1)"),
    ] {
        tx.execute_unprepared(&sql).await.unwrap();
    }
    ensure_index(&tx, &table, &index, &["id"], true)
        .await
        .unwrap();
    assert!(index_exists(&tx, &table, &index).await.unwrap());
    assert!(drop_index_if_exists(&tx, &table, &index).await.unwrap());
    assert!(!index_exists(&tx, &table, &index).await.unwrap());
    tx.rollback().await.unwrap();
    db.close().await.unwrap();
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn sqlite_a_temporary_table_does_not_redirect_the_ddl_guard() {
    verify_shadow(sea_orm::Database::connect("sqlite::memory:").await.unwrap()).await;
}

#[cfg(feature = "seaorm-postgres")]
#[tokio::test]
#[ignore = "requires KXED_TEST_AUTH_DATABASE_URL for PostgreSQL"]
async fn postgres_a_temporary_table_does_not_redirect_the_ddl_guard() {
    let url = std::env::var("KXED_TEST_AUTH_DATABASE_URL").unwrap();
    let db = sea_orm::Database::connect(url).await.unwrap();
    assert_eq!(db.get_database_backend(), sea_orm::DbBackend::Postgres);
    verify_shadow(db).await;
}
