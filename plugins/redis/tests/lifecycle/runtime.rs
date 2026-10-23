use crate::logs::Logs;
use crate::server::FakeRedis;
use crate::{eventually, manager, redis_status, POOL_SIZE};
use kxed_core::plugin::{PluginError, PluginPhase};
use kxed_plugin_redis::fred::interfaces::ClientLike;
use kxed_plugin_redis::RedisPool;
use std::time::{Duration, Instant};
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
    kxed_core::testing::pin_callsite_interest();
    let server = FakeRedis::start().await;
    let mut manager = manager(
        server.url(),
        &[
            ("redis.health_check_interval", "1s"),
            ("redis.health_check_failure_threshold", "1"),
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

/// 业务连接停止应答、命令堆在 pool 里时，探测走独立连接，readiness 不因繁忙而降级。
#[tokio::test]
async fn a_saturated_business_pool_does_not_degrade_readiness() {
    let server = FakeRedis::start().await;
    let mut manager = manager(
        server.url(),
        &[
            ("redis.health_check_interval", "1s"),
            ("redis.health_check_timeout", "300ms"),
            ("redis.health_check_failure_threshold", "1"),
            ("redis.command_timeout", "30s"),
        ],
    );
    manager.boot().await.unwrap();
    let pool = manager.app_state().require::<RedisPool>().unwrap();
    server.hold_first_connections(POOL_SIZE as usize);
    let probed = server.info_replies();
    let queued = (0..4)
        .map(|index| {
            let client = pool.clients()[index % POOL_SIZE as usize].clone();
            tokio::spawn(async move { client.ping::<String>(None).await })
        })
        .collect::<Vec<_>>();

    // 探测逐轮串行：第三次应答时，扣住连接之后才开始的那一轮已把结论写进 readiness。
    eventually("two full probes while the pool is held", || {
        server.info_replies() >= probed + 3
    })
    .await;
    assert!(redis_status(&manager).ready);

    server.hold_first_connections(0);
    for call in queued {
        call.await.unwrap().unwrap();
    }
    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_primary_demoted_to_replica_degrades_readiness_although_ping_succeeds() {
    let server = FakeRedis::start().await;
    let mut manager = manager(
        server.url(),
        &[
            ("redis.health_check_interval", "1s"),
            ("redis.health_check_failure_threshold", "1"),
        ],
    );
    manager.boot().await.unwrap();
    assert!(redis_status(&manager).ready);

    server.become_replica(true);
    eventually("the replica role to degrade readiness", || {
        !redis_status(&manager).ready
    })
    .await;
    let reason = redis_status(&manager).transient_reason.unwrap_or_default();
    assert!(reason.contains("replica"), "{reason}");

    server.become_replica(false);
    eventually("promotion back to primary to restore readiness", || {
        redis_status(&manager).ready
    })
    .await;
    manager.shutdown().await.unwrap();
}

/// DNS 故障转移后旧主节点不断开探测连接：探测读到 replica 角色要重连，落到新主节点后 readiness 恢复。
#[tokio::test]
async fn a_dns_failover_moves_the_probe_to_the_new_primary() {
    let server = FakeRedis::start().await;
    let mut manager = manager(
        server.url(),
        &[
            ("redis.health_check_interval", "1s"),
            ("redis.health_check_failure_threshold", "1"),
        ],
    );
    manager.boot().await.unwrap();
    let accepted = server.accepted_connections();

    server.fail_over_to_new_primary();
    eventually("the demoted endpoint to degrade readiness", || {
        !redis_status(&manager).ready
    })
    .await;
    eventually("the probe reconnect to reach the new primary", || {
        redis_status(&manager).ready
    })
    .await;
    assert!(server.accepted_connections() > accepted);
    manager.shutdown().await.unwrap();
}

/// 黑洞：已建连接不再被读、也不断开，命令超时本身不断连。unresponsive 检查要把
/// 业务连接与探测连接都换成新连接，命令随后成功，readiness 先转红再恢复，plugin 不重启。
#[tokio::test]
async fn blackholed_connections_are_replaced_by_unresponsive_detection() {
    let server = FakeRedis::start().await;
    let mut manager = manager(
        server.url(),
        &[
            ("redis.health_check_interval", "1s"),
            ("redis.health_check_timeout", "300ms"),
            ("redis.health_check_failure_threshold", "1"),
            ("redis.command_timeout", "300ms"),
            ("redis.reconnect_initial_backoff", "1ms"),
            ("redis.reconnect_max_backoff", "50ms"),
        ],
    );
    manager.boot().await.unwrap();
    let pool = manager.app_state().require::<RedisPool>().unwrap();
    let accepted = server.accepted_connections();
    server.hold_first_connections(accepted);

    eventually("the blackholed probe to degrade readiness", || {
        !redis_status(&manager).ready
    })
    .await;
    for client in pool.clients() {
        let started = Instant::now();
        let _ = client.ping::<String>(None).await;
        // 快的一侧是 command_timeout（300ms），慢的一侧是黑洞连接上无限挂起，由 EVENT_LIMIT 兜底。
        assert!(
            started.elapsed()
                < kxed_core::testing::geometric_midpoint(
                    Duration::from_millis(300),
                    kxed_core::testing::EVENT_LIMIT
                ),
            "{:?}",
            started.elapsed()
        );
    }
    eventually(
        "unresponsive detection to open replacement connections",
        || server.accepted_connections() > accepted + POOL_SIZE as usize,
    )
    .await;
    eventually("a probe on a fresh connection to restore readiness", || {
        redis_status(&manager).ready
    })
    .await;
    for client in pool.clients() {
        let deadline = Instant::now() + kxed_core::testing::EVENT_LIMIT;
        while client.ping::<String>(None).await.is_err() {
            assert!(
                Instant::now() < deadline,
                "commands never moved off the blackhole"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    assert!(manager.readiness().failures().is_empty());
    manager.shutdown().await.unwrap();
}

/// 业务 client 重连失败时 Fred 不结束 router task，health task 要把这些错误写进日志。
#[tokio::test]
async fn failed_pool_reconnects_are_logged() {
    let logs = Logs::default();
    let _logs = tracing::subscriber::set_default(logs.clone());
    kxed_core::testing::pin_callsite_interest();
    let server = FakeRedis::start().await;
    let mut manager = manager(
        server.url(),
        &[
            ("redis.health_check_interval", "1s"),
            ("redis.reconnect_initial_backoff", "1ms"),
            ("redis.reconnect_max_backoff", "50ms"),
        ],
    );
    manager.boot().await.unwrap();

    server.kill();
    eventually("a pool reconnect failure to be logged", || {
        logs.contains(
            Level::WARN,
            "message",
            "redis pool connections failed since the last health check",
        )
    })
    .await;
    let _ = manager.shutdown().await;
}

/// 重连握手中的 client 收不到 QUIT，shutdown 不能等满剩余期限，否则其后 plugin 的 shutdown 拿不到预算。
#[tokio::test]
async fn shutdown_during_a_stalled_reconnect_does_not_wait_out_the_deadline() {
    let server = FakeRedis::start().await;
    let mut manager = manager(
        server.url(),
        &[
            ("redis.connect_timeout", "60s"),
            ("redis.command_timeout", "60s"),
            ("redis.reconnect_initial_backoff", "1ms"),
            ("redis.reconnect_max_backoff", "1ms"),
        ],
    );
    manager.set_shutdown_timeout(kxed_core::testing::UNTESTED_DEADLINE);
    manager.boot().await.unwrap();
    let accepted = server.accepted_connections();
    server.stall_reconnects();
    eventually("every client to stall in a reconnect handshake", || {
        server.accepted_connections() >= accepted + POOL_SIZE as usize
    })
    .await;

    let started = Instant::now();
    let result = manager.shutdown().await;
    let elapsed = started.elapsed();
    // 放弃 QUIT 没有声明期限，上界取停机预算的五分之一，与等满预算区分。
    assert!(
        elapsed < kxed_core::testing::UNTESTED_DEADLINE / 5,
        "redis shutdown waited {elapsed:?} for a QUIT that cannot be delivered; {result:?}"
    );
    result.unwrap();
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
            ("redis.health_check_interval", "1s"),
            ("redis.reconnect_max_attempts", "1"),
            ("redis.reconnect_initial_backoff", "1ms"),
            ("redis.reconnect_max_backoff", "1ms"),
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
