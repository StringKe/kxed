//! 数据库停机时 `min_connections` 维护任务在退避里反复建连，占着池的一个 size；关池要随即放弃它，不能等维护期限（300 s）用完。业务进程在库停机又恢复之后停机，曾因此在 `database close timed out` 上以 1 退出。
#![cfg(feature = "seaorm-postgres")]

use kxed_core::testing::EVENT_LIMIT;
use kxed_plugins::seaorm::sea_orm::sqlx::postgres::PgPoolOptions;
use std::time::Duration;

#[tokio::test]
async fn closing_a_pool_abandons_the_min_connections_retry_against_a_refused_server() {
    // 只 bind 不 listen：端口一直占着、连接被拒；端口 0 在 macOS 上得 EADDRNOTAVAIL，维护任务不重试。
    let refused = tokio::net::TcpSocket::new_v4().unwrap();
    refused.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let port = refused.local_addr().unwrap().port();
    let pool = PgPoolOptions::new()
        .min_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .connect_lazy(&format!("postgres://kxed:kxed@127.0.0.1:{port}/kxed"))
        .unwrap();
    tokio::time::timeout(EVENT_LIMIT, async {
        while pool.size() == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the maintenance task reserves a slot before it connects");
    tokio::time::timeout(EVENT_LIMIT, pool.close())
        .await
        .expect(
            "closing the pool waited for the refused maintenance connect to run out its deadline",
        );
    assert_eq!(pool.size(), 0);
}
