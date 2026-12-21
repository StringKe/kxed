use super::{
    is_sharded_pubsub_unsupported, sharded_channel_name, ActiveSubscription, PubsubMode,
    RedisWakeupBus, RedisWakeupSubscriber,
};
use fred::error::{Error, ErrorKind};
use fred::interfaces::EventInterface;
use fred::prelude::{Client, ClientLike, Config, Pool};
use fred::util::redis_keyslot;
use kxed_core::testing::EVENT_LIMIT;
use std::collections::BTreeSet;
use std::time::Duration;

const QUIET_WINDOW: Duration = Duration::from_millis(120);
const PUBLISH_SETTLE: Duration = Duration::from_millis(50);

#[test]
fn sharded_channel_name_wraps_and_escapes_braces_without_collisions() {
    assert_eq!(sharded_channel_name(""), "{%00}");
    assert_eq!(
        sharded_channel_name("kxed:outbox:wakeup:orders"),
        "{kxed:outbox:wakeup:orders}"
    );
    assert_eq!(
        sharded_channel_name("kxed:{bad}:orders%25"),
        "{kxed:%7Bbad%7D:orders%2525}"
    );
    let slots: BTreeSet<u16> = (0..64)
        .map(|i| redis_keyslot(sharded_channel_name(&format!("kxed:{{same}}:ch-{i}")).as_bytes()))
        .collect();
    assert!(
        slots.len() > 16,
        "escaped sharded channels must spread across cluster slots: {slots:?}"
    );
}

#[test]
fn unsupported_sharded_pubsub_error_classifier_matches_legacy_server_replies() {
    assert!(is_sharded_pubsub_unsupported(&Error::new(
        ErrorKind::InvalidCommand,
        "ERR unknown command 'SSUBSCRIBE', with args beginning with: ...",
    )));
    assert!(is_sharded_pubsub_unsupported(&Error::new(
        ErrorKind::Unknown,
        "ERR Command SPUBLISH is not supported",
    )));
    assert!(!is_sharded_pubsub_unsupported(&Error::new(
        ErrorKind::Timeout,
        "Request timed out.",
    )));
    assert!(!is_sharded_pubsub_unsupported(&Error::new(
        ErrorKind::IO,
        "Connection reset by peer.",
    )));
}

#[tokio::test]
async fn disabled_subscriber_and_local_only_bus_work_without_redis() {
    let bus = RedisWakeupBus::new("kxed:test:local", None);
    let notified = bus.local_notifier();
    let waiter = tokio::spawn(async move {
        notified.notified().await;
    });
    tokio::task::yield_now().await;
    bus.notify().await;
    tokio::time::timeout(EVENT_LIMIT, waiter)
        .await
        .expect("local notify should wake waiter")
        .unwrap();

    let mut sub = RedisWakeupSubscriber::disabled("kxed:test:local");
    assert!(!sub.is_active());
    assert!(!sub.is_sharded());
    assert!(sub.recv_event().await.is_none());
}

#[tokio::test]
async fn subscriber_degrades_to_none_when_connection_task_exits() {
    for needs_resubscribe in [false, true] {
        let client = Client::new(Config::default(), None, None, None);
        let (done_tx, done_rx) = tokio::sync::oneshot::channel::<()>();
        let conn_task = tokio::spawn(async move {
            let _ = done_rx.await;
        });
        let mut sub = RedisWakeupSubscriber {
            channel: "kxed:outbox:test".to_owned(),
            active: Some(ActiveSubscription {
                messages: client.message_rx(),
                reconnects: client.reconnect_rx(),
                cluster_changes: client.cluster_change_rx(),
                client,
                conn_task,
                mode: PubsubMode::Sharded,
                wire_channel: "{kxed:outbox:test}".to_owned(),
                clustered: true,
                needs_resubscribe,
            }),
        };
        assert!(sub.is_active());
        assert!(sub.is_sharded());

        // 模拟底层连接任务退出（如重连耗尽、认证失败或 router 终止），即使 RedisClient 仍被持有也须立即降级。
        let _ = done_tx.send(());
        let outcome = tokio::time::timeout(EVENT_LIMIT, sub.recv_event())
            .await
            .expect("recv_event must not hang or loop after conn_task exits");
        assert!(outcome.is_none(), "needs_resubscribe={needs_resubscribe}");
        assert!(!sub.is_active(), "needs_resubscribe={needs_resubscribe}");
        assert!(!sub.is_sharded(), "needs_resubscribe={needs_resubscribe}");
    }
}

#[tokio::test]
#[ignore = "requires local Redis on 127.0.0.1:6379 (or KXED_TEST_REDIS_URL)"]
async fn real_redis_pubsub_wakes_subscriber_across_connections() {
    let url = std::env::var("KXED_TEST_REDIS_URL")
        .unwrap_or_else(|_| "redis://127.0.0.1:6379".to_owned());
    let config = Config::from_url(&url).expect("valid redis url");
    let pool = Pool::new(config, None, None, None, 2).expect("build redis pool");
    let conn = pool.connect();
    pool.wait_for_connect().await.expect("connect local redis");

    let channel = format!("kxed:outbox:wakeup:test:{}", std::process::id());
    let mut sub = RedisWakeupSubscriber::connect(&pool, channel.clone()).await;
    assert!(sub.is_active(), "subscriber must be active on live redis");
    assert!(!sub.is_sharded(), "standalone uses legacy pubsub");

    let bus = RedisWakeupBus::new(channel, Some(pool.clone()));
    let recv_task = tokio::spawn(async move {
        let woke = sub.recv_event().await.is_some();
        sub.close().await;
        woke
    });
    tokio::time::sleep(PUBLISH_SETTLE).await;
    bus.notify().await;

    let woke = tokio::time::timeout(EVENT_LIMIT, recv_task)
        .await
        .expect("redis pubsub should wake subscriber within EVENT_LIMIT")
        .unwrap();
    assert!(woke);

    let _ = pool.quit().await;
    conn.abort();
}

#[tokio::test]
#[ignore = "needs KXED_TEST_REDIS_CLUSTER_URL pointing to a Redis Cluster"]
async fn real_redis_cluster_sharded_pubsub_wakes_subscriber_without_spurious_wakeup() {
    let url = std::env::var("KXED_TEST_REDIS_CLUSTER_URL")
        .expect("set KXED_TEST_REDIS_CLUSTER_URL to a Redis Cluster");
    let config = Config::from_url(&url).expect("valid cluster url");
    let pool = Pool::new(config, None, None, None, 2).expect("build cluster pool");
    let conn = pool.connect();
    pool.wait_for_connect().await.expect("connect cluster");

    let channel = format!("kxed:outbox:{{wakeup}}:cluster:{}", std::process::id());
    let mut sub = RedisWakeupSubscriber::connect(&pool, channel.clone()).await;
    assert!(
        sub.is_active(),
        "subscriber must be active on live Redis Cluster"
    );
    assert!(
        sub.is_sharded(),
        "Redis 7+/Valkey Cluster should negotiate sharded pubsub (SSUBSCRIBE)"
    );

    // 首次连接完成后的静默窗口内不应产生虚假的初始连接重连事件。
    assert!(
        tokio::time::timeout(QUIET_WINDOW, sub.recv_event())
            .await
            .is_err(),
        "must not fire spurious reconnect event immediately after connect"
    );

    let bus = RedisWakeupBus::new(channel, Some(pool.clone()));
    let recv_task = tokio::spawn(async move {
        let woke = sub.recv_event().await.is_some();
        sub.close().await;
        woke
    });
    tokio::time::sleep(PUBLISH_SETTLE).await;
    bus.notify().await;

    let woke = tokio::time::timeout(EVENT_LIMIT, recv_task)
        .await
        .expect("redis cluster sharded pubsub should wake subscriber within EVENT_LIMIT")
        .unwrap();
    assert!(woke);

    let _ = pool.quit().await;
    conn.abort();
}
