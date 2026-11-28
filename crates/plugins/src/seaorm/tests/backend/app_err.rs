//! `DbErr` 经 `?` 成 `AppErr` 的分类在真实服务端错误上成立：core 不认 driver 类型，只按错误码与 MySQL 错误号文本判定。

use super::{server_with, unique_table};
use kxed_core::{AppErr, CallFailure, FailureClass};
use sea_orm::{ConnectionTrait, Database, DatabaseConnection, DbErr};

pub(super) fn assert_app_err(error: DbErr, status: u16, code: &str, class: FailureClass) {
    let label = format!("{error:?}");
    let app = AppErr::from(error);
    assert_eq!(app.status().as_u16(), status, "{label}");
    assert_eq!(app.code(), Some(code), "{label}");
    assert_eq!(CallFailure::class(&app), class, "{label}");
}

async fn table_with_one_row(db: &DatabaseConnection) -> String {
    let table = unique_table("kxed_app_err");
    let create = format!("CREATE TABLE {table} (id INTEGER NOT NULL PRIMARY KEY)");
    db.execute_unprepared(&create).await.unwrap();
    insert_first_row(db, &table).await.unwrap();
    table
}

async fn insert_first_row(db: &DatabaseConnection, table: &str) -> Result<(), DbErr> {
    let insert = format!("INSERT INTO {table} (id) VALUES (1)");
    db.execute_unprepared(&insert).await.map(drop)
}

async fn drop_table(db: &DatabaseConnection, table: &str) {
    db.execute_unprepared(&format!("DROP TABLE {table}"))
        .await
        .unwrap();
}

/// 主键冲突是确定的 409；以数字加冒号开头的 `RAISE` 文本不能被当成 MySQL 错误号而误判为可重试。
#[cfg(feature = "seaorm-postgres")]
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated PostgreSQL test database"]
async fn postgres_errors_convert_to_app_err_by_class() {
    let db = Database::connect(server_with("postgres")).await.unwrap();
    let table = table_with_one_row(&db).await;
    let duplicate = insert_first_row(&db, &table).await.unwrap_err();
    assert_app_err(
        duplicate,
        409,
        "database_unique_violation",
        FailureClass::Settled,
    );
    let raised = db
        .execute_unprepared("DO $$ BEGIN RAISE EXCEPTION '1205: raised by the application'; END $$")
        .await
        .unwrap_err();
    assert_app_err(raised, 500, "database_failed", FailureClass::Indeterminate);
    drop_table(&db, &table).await;
    db.close().await.unwrap();
}

/// MySQL 与 TiDB 都跑：锁等待超时（1205）的 SQLSTATE 只是 `HY000`，靠错误号判为 503 `database_busy`。
#[cfg(feature = "seaorm-mysql")]
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated MySQL or TiDB test database"]
async fn mysql_errors_convert_to_app_err_by_class() {
    use sea_orm::TransactionTrait;
    let url = server_with("mysql");
    let db = Database::connect(&url).await.unwrap();
    let table = table_with_one_row(&db).await;
    let duplicate = insert_first_row(&db, &table).await.unwrap_err();
    assert_app_err(
        duplicate,
        409,
        "database_unique_violation",
        FailureClass::Settled,
    );

    let lock = format!("SELECT id FROM {table} WHERE id = 1 FOR UPDATE");
    let holder = db.begin().await.unwrap();
    holder.execute_unprepared(&lock).await.unwrap();
    let other = Database::connect(&url).await.unwrap();
    let waiter = other.begin().await.unwrap();
    waiter
        .execute_unprepared("SET SESSION innodb_lock_wait_timeout = 1")
        .await
        .unwrap();
    let timed_out = waiter
        .execute_unprepared(&lock)
        .await
        .expect_err("the row lock is held by another transaction");
    assert_app_err(timed_out, 503, "database_busy", FailureClass::NotExecuted);
    waiter.rollback().await.unwrap();
    holder.rollback().await.unwrap();
    other.close().await.unwrap();
    drop_table(&db, &table).await;
    db.close().await.unwrap();
}
