//! MySQL 探测或预处理在等回包时被取消，原连接不能再次借出。

use super::proxy::Proxy;
use super::{config, idle, scalar, server_with};
use crate::seaorm::tests::metrics_support::Counters;
use sea_orm::{
    ConnectionTrait, Database, DatabaseConnection, DbBackend, Statement, TransactionTrait,
};
use std::future::Future;
use std::time::Duration;

/// 回包被扣住时取消 `cancelled` 发出的请求，解冻后同一个池上的事务与查询都读到自己的回复。
async fn cancel_then_reuse<F, T>(cancelled: impl Fn(DatabaseConnection) -> F)
where
    F: Future<Output = T>,
{
    let url = server_with("mysql");
    let counters = Counters::default();
    let _guard = metrics::set_default_local_recorder(&counters);
    let proxy = Proxy::start(&url).await;
    let pool = Database::connect(config(&proxy.url, false).connect_options())
        .await
        .unwrap();
    assert_eq!(scalar(&pool, "SELECT CAST(1 AS SIGNED)").await, 1);
    for round in 1..=3 {
        let before = super::session(&pool).await;
        idle(&pool).await;
        proxy.freeze();
        let request =
            tokio::time::timeout(Duration::from_millis(300), cancelled(pool.clone())).await;
        assert!(
            request.is_err(),
            "the request must still wait for its withheld reply"
        );
        proxy.thaw();
        idle(&pool).await;
        let transaction = pool.begin().await.expect("BEGIN reads its own reply");
        transaction.rollback().await.unwrap();
        assert_eq!(scalar(&pool, "SELECT CAST(42 AS SIGNED)").await, 42);
        assert_eq!(scalar(&pool, "SELECT CAST(43 AS SIGNED)").await, 43);
        let closed = "kxed_database_release_close_total{reason=error}";
        assert_eq!(
            counters.value(closed),
            round,
            "the out-of-sync connection is closed on release"
        );
        let after = super::session(&pool).await;
        assert_ne!(before, after);
        pool.ping().await.unwrap();
        assert_eq!(super::session(&pool).await, after);
    }
    pool.close().await.unwrap();
}

#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated MySQL or TiDB test database"]
async fn a_cancelled_ping_does_not_shift_later_replies_on_mysql() {
    cancel_then_reuse(|pool| async move { pool.ping().await }).await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated MySQL or TiDB test database"]
async fn a_cancelled_prepare_does_not_shift_later_replies_on_mysql() {
    cancel_then_reuse(|pool| async move {
        let sql = "SELECT CAST(? AS SIGNED) AS prepared_once";
        let statement = Statement::from_sql_and_values(DbBackend::MySql, sql, [7_i64.into()]);
        pool.query_one_raw(statement).await
    })
    .await;
}
