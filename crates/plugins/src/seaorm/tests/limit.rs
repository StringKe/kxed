#![cfg(feature = "seaorm-sqlite")]

use super::super::*;
use kxed_core::plugin::PluginManager;
use kxed_core::ConfigLoader;
use sea_orm::{DbErr, TransactionTrait};

fn loader(url: &str) -> ConfigLoader {
    ConfigLoader::testing()
        .with_override("database.url", url)
        .unwrap()
}

#[test]
fn url_and_pool_limits_are_inclusive_and_fail_closed_one_beyond() {
    let prefix = "sqlite:";
    let longest = format!("{prefix}{}", "d".repeat(8_192 - prefix.len()));
    let accepted = loader(&longest)
        .with_override("database.max_connections", 256)
        .unwrap()
        .with_override("database.min_connections", 256)
        .unwrap()
        .load()
        .unwrap();
    let config = accepted.config::<DatabaseConfig>().unwrap();
    assert_eq!(config.connect_options().get_max_connections(), Some(256));

    let oversized = format!("{longest}d");
    let error = loader(&oversized)
        .load()
        .unwrap()
        .config::<DatabaseConfig>()
        .err()
        .map(|error| error.to_string())
        .unwrap();
    assert!(
        error.contains("8192 bytes") && !error.contains("ddd"),
        "{error}"
    );
    let error = loader("sqlite::memory:")
        .with_override("database.max_connections", 257)
        .unwrap()
        .load()
        .unwrap()
        .config::<DatabaseConfig>()
        .err()
        .map(|error| error.to_string())
        .unwrap();
    assert!(error.contains("max_connections"), "{error}");
}

/// 256 条连接同时借出后，第 257 次借用在 acquire 期限内以超时返回；归还一条后立即可借。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pool_of_256_lends_every_connection_and_times_out_the_next() {
    let repository = loader("sqlite::memory:")
        .with_override("database.max_connections", 256)
        .unwrap()
        .with_override("database.acquire_timeout", "200ms")
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let connection = manager.app_state().require::<DatabaseConnection>().unwrap();

    let mut held = Vec::with_capacity(256);
    for _ in 0..256 {
        held.push(
            connection
                .begin()
                .await
                .expect("every pooled connection can be lent"),
        );
    }
    let started = std::time::Instant::now();
    let error = connection
        .begin()
        .await
        .expect_err("the 257th borrow must wait out the acquire deadline");
    assert!(matches!(error, DbErr::ConnectionAcquire(_)), "{error}");
    assert!(
        started.elapsed()
            < kxed_core::testing::geometric_midpoint(
                std::time::Duration::from_millis(200),
                kxed_core::testing::EVENT_LIMIT
            ),
        "{:?}",
        started.elapsed()
    );

    drop(held.pop());
    let again = connection
        .begin()
        .await
        .expect("a returned connection is lent again");
    drop(again);
    drop(held);
    manager.shutdown().await.unwrap();
}
