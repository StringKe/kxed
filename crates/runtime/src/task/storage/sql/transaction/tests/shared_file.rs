use super::super::super::{SqlTaskStore, SqlTaskStoreConfig};
use sea_orm::{ConnectOptions, ConnectionTrait, Database, Statement};
use std::time::Duration;

/// 业务连接与 Task 存储共用一个 SQLite 文件时，Task 事务从 BEGIN 起就持有写锁：先读后写之间业务写不能插进来提交，写入也就不会因快照过期得到 BUSY。
#[tokio::test]
async fn a_task_transaction_can_write_after_reading_while_business_writes_compete() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("shared.sqlite");
    let url = format!("sqlite://{}?mode=rwc", file.display());
    let store = SqlTaskStore::connect(&SqlTaskStoreConfig::default().with_url(url.clone()))
        .await
        .unwrap();
    let mut options = ConnectOptions::new(url);
    options
        .max_connections(1)
        .sqlx_logging(false)
        .map_sqlx_sqlite_opts(|sqlite| sqlite.busy_timeout(Duration::ZERO));
    let business = Database::connect(options).await.unwrap();
    business
        .execute_unprepared("CREATE TABLE business_rows (id INTEGER PRIMARY KEY, n INTEGER)")
        .await
        .unwrap();
    let insert = "INSERT INTO business_rows (n) VALUES (1)";
    let count = || {
        Statement::from_string(
            sea_orm::DbBackend::Sqlite,
            "SELECT COUNT(*) FROM business_rows",
        )
    };

    let transaction = store.begin_transaction().await.unwrap();
    transaction.query_one_raw(count()).await.unwrap();
    let competing = business.execute_unprepared(insert).await;
    transaction
        .execute_unprepared(insert)
        .await
        .expect("a task transaction still writes after its first read");
    transaction.commit().await.unwrap();

    assert!(
        competing.is_err(),
        "a business write must not commit inside an open task transaction"
    );
    business
        .execute_unprepared(insert)
        .await
        .expect("business writes resume once the task transaction commits");
    let row = business.query_one_raw(count()).await.unwrap().unwrap();
    assert_eq!(row.try_get_by_index::<i64>(0).unwrap(), 2);
    business.close().await.unwrap();
    store.close().await.unwrap();
}
