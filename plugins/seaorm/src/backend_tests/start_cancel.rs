use super::proxy::Proxy;
use super::server_with;
use crate::SeaOrmPlugin;
use kxed_core::audit::MYSQL_VERSION_QUERY;
use kxed_core::plugin::PluginManager;
use kxed_core::ConfigLoader;
use std::future::Future;
use std::pin::pin;
use std::task::Poll;
use std::time::Duration;

/// 两条连接的池在 MySQL 方言检测处被取消：manager 回滚调用的 shutdown 拿得到连接池并立即关掉空闲连接，
/// 不留给卡住的归还检查去等满 `release_ping_timeout`。
#[tokio::test]
#[ignore = "requires KXED_SEAORM_TEST_DATABASE_URL pointing to an isolated MySQL or TiDB test database"]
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
        .with_override("database.release_ping_timeout_ms", 10_000)
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    {
        let mut boot = pin!(manager.boot());
        for _ in 0..500 {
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
            if proxy.holds() && proxy.live() == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            proxy.holds(),
            "dialect detection never reached the database"
        );
        assert_eq!(
            proxy.live(),
            2,
            "the pool never opened its second connection"
        );
    }
    let _ = manager.shutdown().await;
    for _ in 0..100 {
        if proxy.live() <= 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        proxy.live() <= 1,
        "the idle pooled connection outlived the shutdown of a cancelled start"
    );
    proxy.thaw();
}
