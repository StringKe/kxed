use crate::logs::Logs;
use crate::server::FakeRedis;
use crate::{eventually, manager, redis_status};
use kxed_core::plugin::{PluginError, PluginPhase};
use tracing::Level;

#[tokio::test]
async fn a_failed_first_ping_rolls_back_and_joins_every_connection() {
    let server = FakeRedis::start().await;
    let mut manager = manager(server.url(), &[]);
    manager.build().unwrap();
    manager.start().await.unwrap();
    server.fail_ping(true);
    let error = manager.ready().await.unwrap_err();
    let PluginError::Lifecycle {
        phase: PluginPhase::Ready,
        source,
        ..
    } = &error
    else {
        panic!("expected a ready failure without rollback errors, got {error}");
    };
    let message = source.to_string();
    assert!(
        message.starts_with("redis health check failed: "),
        "{message}"
    );
    assert!(message.contains("injected ping failure"), "{message}");
    eventually("the rolled back pool to close its connections", || {
        server.open_connections() == 0
    })
    .await;
}

#[tokio::test]
async fn health_degrades_after_the_threshold_and_recovers_on_one_success() {
    let logs = Logs::default();
    let _logs = tracing::subscriber::set_default(logs.clone());
    let server = FakeRedis::start().await;
    let mut manager = manager(
        server.url(),
        &[
            ("redis.health_check_interval_secs", 1),
            ("redis.health_failure_threshold", 1),
        ],
    );
    manager.boot().await.unwrap();
    assert!(redis_status(&manager).ready);

    server.fail_ping(true);
    eventually("the failing probe to degrade readiness", || {
        !redis_status(&manager).ready
    })
    .await;
    let reason = redis_status(&manager).transient_reason.unwrap_or_default();
    assert!(reason.contains("injected ping failure"), "{reason}");
    assert!(manager.readiness().failures().is_empty());
    assert!(
        logs.contains(Level::WARN, "error", "injected ping failure"),
        "{:?}",
        logs.entries()
    );

    server.fail_ping(false);
    eventually("one successful probe to restore readiness", || {
        redis_status(&manager).ready
    })
    .await;
    assert!(
        logs.contains(Level::INFO, "message", "recovered"),
        "{:?}",
        logs.entries()
    );

    manager.shutdown().await.unwrap();
    eventually("shutdown to close every connection", || {
        server.open_connections() == 0
    })
    .await;
}

#[tokio::test]
async fn an_exhausted_reconnect_policy_fails_the_plugin() {
    let server = FakeRedis::start().await;
    let mut manager = manager(
        server.url(),
        &[
            ("redis.health_check_interval_secs", 1),
            ("redis.reconnect_max_attempts", 1),
            ("redis.reconnect_min_delay_ms", 1),
            ("redis.reconnect_max_delay_ms", 1),
        ],
    );
    manager.boot().await.unwrap();
    server.kill();
    eventually("the exited connection task to fail the plugin", || {
        !manager.readiness().failures().is_empty()
    })
    .await;
    let failures = manager.readiness().failures();
    let message = failures
        .iter()
        .flat_map(|(_, messages)| messages)
        .cloned()
        .collect::<Vec<_>>()
        .join("; ");
    assert!(
        message.contains("redis connection task exited"),
        "{message}"
    );
    assert!(!manager.readiness().is_ready());
    let _ = manager.shutdown().await;
}
