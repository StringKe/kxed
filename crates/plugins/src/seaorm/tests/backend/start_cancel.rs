use super::proxy::Proxy;
use super::server_with;
use crate::seaorm::SeaOrmPlugin;
use kxed_core::audit::MYSQL_VERSION_QUERY;
use kxed_core::plugin::PluginManager;
use kxed_core::testing::{geometric_midpoint, EVENT_LIMIT};
use kxed_core::ConfigLoader;
use std::future::Future;
use std::pin::pin;
use std::task::Poll;
use std::time::Duration;

/// 与下面写进 `database.release_ping_timeout` 的 `10s` 相同。
const RELEASE_PING_TIMEOUT: Duration = Duration::from_secs(10);

/// 两条连接的池在 MySQL 方言检测处被取消：manager 回滚调用的 shutdown 拿得到连接池并关掉空闲连接，空闲连接不随卡住的归还检查留到 `release_ping_timeout`。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated MySQL or TiDB test database"]
async fn a_start_cancelled_during_dialect_detection_closes_its_pool_on_shutdown() {
    let server = server_with("mysql");
    // 代理按明文语句识别方言检测，TLS 会让它看不到。
    let separator = if server.contains('?') { '&' } else { '?' };
    let plaintext = format!("{server}{separator}ssl-mode=disabled");
    let proxy = Proxy::holding(&plaintext, Some(MYSQL_VERSION_QUERY.as_bytes())).await;
    let repository = ConfigLoader::testing()
        .with_override("database.url", proxy.url.as_str())
        .unwrap()
        .with_override("database.max_connections", 2)
        .unwrap()
        .with_override("database.min_connections", 2)
        .unwrap()
        .with_override("database.release_ping_timeout", "10s")
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    {
        let mut boot = pin!(manager.boot());
        let reached = tokio::time::timeout(EVENT_LIMIT, async {
            while !(proxy.holds() && proxy.live() == 2) {
                let pending = std::future::poll_fn(|cx| match boot.as_mut().poll(cx) {
                    Poll::Ready(result) => Poll::Ready(Some(result)),
                    Poll::Pending => Poll::Ready(None),
                })
                .await;
                if let Some(result) = pending {
                    panic!(
                        "start finished while its reply was withheld (holds={}): {result:?}",
                        proxy.holds()
                    );
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(
            reached.is_ok(),
            "dialect detection never held both pooled connections (holds={}, live={})",
            proxy.holds(),
            proxy.live()
        );
    }
    let _ = manager.shutdown().await;
    // 关池发生在 shutdown 里；留到 release_ping_timeout 才关的连接要等过这个上界。
    let bound = geometric_midpoint(Duration::from_secs(1), RELEASE_PING_TIMEOUT);
    let closed = tokio::time::timeout(bound, async {
        while proxy.live() > 1 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(
        closed.is_ok(),
        "the idle pooled connection outlived the shutdown of a cancelled start"
    );
    proxy.thaw();
}
