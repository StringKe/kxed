use crate::server::FakeRedis;
use crate::{eventually, manager, POOL_SIZE};
use kxed_core::plugin::{PluginError, PluginPhase};
use kxed_plugin_redis::fred::prelude::{Builder, ClientLike, Config, ReconnectPolicy};
use std::time::Duration;

const SLOW_SERVER: [(&str, &str); 2] = [
    ("redis.connection_timeout", "30s"),
    ("redis.command_timeout", "30s"),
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
async fn a_peer_closing_during_authentication_fails_start_as_an_io_error() {
    let server = FakeRedis::start().await;
    server.close_first_handshakes(usize::MAX);
    let url = server.url().replace("redis://", "redis://:secret@");
    let error = manager(&url, &[]).boot().await.unwrap_err();
    let message = start_failure(&error).to_string();
    assert!(
        message.contains("IO Error: Connection closed before reply"),
        "{message}"
    );
    assert!(!message.contains("Expected string"), "{message}");
}

#[tokio::test]
async fn a_client_without_fail_fast_reconnects_past_a_handshake_closed_by_the_peer() {
    let server = FakeRedis::start().await;
    server.close_first_handshakes(1);
    let mut config =
        Config::from_url(&server.url().replace("redis://", "redis://:secret@")).unwrap();
    config.fail_fast = false;
    let client = Builder::from_config(config)
        .set_policy(ReconnectPolicy::new_constant(0, 20))
        .build()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), client.init())
        .await
        .expect("init retries the closed handshake")
        .unwrap();
    assert!(server.accepted_connections() >= 2);
    client.quit().await.unwrap();
}

#[tokio::test]
async fn a_startup_timeout_reports_only_the_timeout_and_reclaims_every_connection() {
    let server = FakeRedis::start().await;
    server.go_silent();
    let mut overrides = SLOW_SERVER.to_vec();
    overrides.push(("redis.startup_timeout", "300ms"));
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
    overrides.push(("redis.startup_timeout", "30s"));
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

/// `redis.url` 为空表示本部署不用 Redis：plugin 正常启动、就绪与关闭，不提供连接池也不连接任何地址。
#[tokio::test]
async fn an_empty_url_starts_without_a_pool() {
    let mut running = kxed_core::testing::PluginHarness::new()
        .plugin(kxed_plugin_redis::RedisPlugin::new())
        .boot()
        .await
        .unwrap();
    assert!(running.state::<kxed_plugin_redis::RedisPool>().is_none());
    assert!(running.readiness().failures().is_empty());
    running.shutdown().await.unwrap();
}
