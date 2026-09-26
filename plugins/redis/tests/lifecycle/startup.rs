use crate::server::FakeRedis;
use crate::{eventually, manager, POOL_SIZE};
use kxed_core::plugin::{PluginError, PluginPhase};
use kxed_plugin_redis::fred::prelude::Builder;

const SLOW_SERVER: [(&str, u64); 2] = [
    ("redis.connection_timeout_ms", 30_000),
    ("redis.command_timeout_ms", 30_000),
];

fn start_failure(error: &PluginError) -> &PluginError {
    match error {
        PluginError::Lifecycle {
            phase: PluginPhase::Start,
            source,
            ..
        } => source,
        other => panic!("expected a start failure, got {other}"),
    }
}

#[tokio::test]
async fn a_refused_connection_reports_the_driver_cause_without_a_rollback_error() {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut manager = manager(&format!("redis://alice:super-secret@127.0.0.1:{port}"), &[]);
    let error = manager.boot().await.unwrap_err();
    let source = start_failure(&error);
    assert!(matches!(source, PluginError::Message(_)), "{error}");
    let message = source.to_string();
    assert!(
        message.starts_with("redis connection failed: "),
        "{message}"
    );
    assert!(message.contains("refused"), "{message}");
    assert!(!message.contains("super-secret"), "{message}");
}

#[tokio::test]
async fn a_startup_timeout_reports_only_the_timeout_and_reclaims_every_connection() {
    let server = FakeRedis::start().await;
    server.go_silent();
    let mut overrides = SLOW_SERVER.to_vec();
    overrides.push(("redis.startup_timeout_ms", 300));
    let mut manager = manager(server.url(), &overrides);
    let error = manager.boot().await.unwrap_err();
    let source = start_failure(&error);
    assert!(matches!(source, PluginError::Message(_)), "{error}");
    assert!(
        source.to_string().starts_with("redis startup timed out"),
        "{error}"
    );
    eventually("the timed out start to close its connections", || {
        server.open_connections() == 0
    })
    .await;
}

#[tokio::test]
async fn a_start_cancelled_while_connecting_releases_every_connection() {
    let server = FakeRedis::start().await;
    server.go_silent();
    let mut overrides = SLOW_SERVER.to_vec();
    overrides.push(("redis.startup_timeout_ms", 30_000));
    let mut manager = manager(server.url(), &overrides);
    tokio::select! {
        result = manager.boot() => panic!("boot must still be connecting: {result:?}"),
        () = eventually("every client to connect", || {
            server.accepted_connections() == POOL_SIZE as usize
        }) => {}
    }
    drop(manager);
    eventually("the cancelled start to close its connections", || {
        server.open_connections() == 0
    })
    .await;
}

#[tokio::test]
async fn a_state_conflict_fails_start_with_the_conflict_and_closes_the_pool() {
    let server = FakeRedis::start().await;
    let mut manager = manager(server.url(), &[]);
    let placeholder = Builder::default_centralized().build_pool(1).unwrap();
    manager.provide(placeholder).unwrap();
    let error = manager.boot().await.unwrap_err();
    let source = start_failure(&error);
    assert!(
        matches!(source, PluginError::DuplicateState { .. }),
        "{error}"
    );
    eventually("the rejected pool to close its connections", || {
        server.open_connections() == 0
    })
    .await;
}
