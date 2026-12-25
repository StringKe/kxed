use super::envelope::{SenderId, decode_envelope, encode_envelope};
use super::mock_server::MockRedisPubsubServer;
use super::protocol::is_sharded_pubsub_unsupported;
use super::{
    AppCtxBroadcast, BroadcastBus, BroadcastChannelName, BroadcastError, BroadcastEvent,
    BroadcastSubscribeOptions, broadcast_channel_name,
};
use crate::redis::{RedisPlugin, key_slot};
use fred::error::{Error, ErrorKind};
use fred::prelude::{Builder, ClientLike, Config, Pool, ReconnectPolicy};
use kxed_core::AppCtx;
use kxed_core::plugin::PluginStopSignal;
use kxed_core::testing::{EVENT_LIMIT, PluginHarness};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::time::Duration;

const QUIET_WINDOW: Duration = Duration::from_millis(80);
const FAST_BACKOFF_MIN: Duration = Duration::from_millis(15);
const FAST_BACKOFF_MAX: Duration = Duration::from_millis(60);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct CacheInvalidate {
    key: String,
    version: u64,
}

async fn connect_pool_with_reconnect(url: &str) -> (Pool, fred::types::ConnectHandle) {
    let config = Config::from_url(url).unwrap();
    let pool = Builder::from_config(config)
        .set_policy(ReconnectPolicy::new_exponential(0, 15, 60, 2))
        .build_pool(1)
        .unwrap();
    let conn = pool.connect();
    pool.wait_for_connect().await.unwrap();
    (pool, conn)
}

#[test]
fn broadcast_channel_name_formats_slug_and_sharded_hash_tags() {
    assert_eq!(
        broadcast_channel_name(Some("shop"), "cache_invalidate"),
        "kxed:broadcast:shop:cache_invalidate"
    );
    assert_eq!(
        broadcast_channel_name(None, "live_push"),
        "kxed:broadcast:default:live_push"
    );
    assert_eq!(
        broadcast_channel_name(Some("   "), "live_push"),
        "kxed:broadcast:default:live_push"
    );

    let channel = BroadcastChannelName::new(Some("orders"), "cache:{item}%1").unwrap();
    assert_eq!(channel.slug(), "orders");
    assert_eq!(channel.topic(), "cache:{item}%1");
    assert_eq!(channel.channel(), "kxed:broadcast:orders:cache:{item}%1");
    assert_eq!(
        channel.sharded_channel(),
        "kxed:broadcast:{orders:cache:%7Bitem%7D%251}"
    );
    assert_eq!(channel.wire_channel(false), channel.channel());
    assert_eq!(channel.wire_channel(true), channel.sharded_channel());

    let err = BroadcastChannelName::new(Some("orders"), "   ").unwrap_err();
    assert!(matches!(err, BroadcastError::InvalidTopic(_)));

    let slots: BTreeSet<u16> = (0..64)
        .map(|index| {
            let name =
                BroadcastChannelName::new(Some("orders"), &format!("{{same}}:t-{index}")).unwrap();
            key_slot(name.sharded_channel())
        })
        .collect();
    assert!(
        slots.len() > 16,
        "escaped sharded broadcast channels must spread across cluster slots: {slots:?}"
    );
}

#[test]
fn envelope_round_trips_binary_payload_and_passes_through_external_messages() {
    let sender_a = SenderId::generate();
    let sender_b = SenderId::generate();
    assert_ne!(sender_a, sender_b);

    let binary = vec![0x00, 0xff, 0x0a, 0x0d, 0x42, 0x7f];
    let encoded = encode_envelope(sender_a, &binary);
    let (decoded_sender, decoded_payload) = decode_envelope(&encoded);
    assert_eq!(decoded_sender, Some(sender_a));
    assert_eq!(decoded_payload, binary.as_slice());

    let raw_external = br#"{"key":"external"}"#;
    let (external_sender, external_payload) = decode_envelope(raw_external);
    assert_eq!(external_sender, None);
    assert_eq!(external_payload, raw_external);
}

#[test]
fn sharded_pubsub_unsupported_classifier_matches_legacy_replies() {
    assert!(is_sharded_pubsub_unsupported(&Error::new(
        ErrorKind::InvalidCommand,
        "ERR unknown command 'SPUBLISH'",
    )));
    assert!(is_sharded_pubsub_unsupported(&Error::new(
        ErrorKind::Unknown,
        "ERR Command SSUBSCRIBE is not supported",
    )));
    assert!(!is_sharded_pubsub_unsupported(&Error::new(
        ErrorKind::Timeout,
        "Request timed out",
    )));
}

#[tokio::test]
async fn local_fallback_supports_fanout_skip_self_lagged_raw_and_stop() {
    let (stop_signal, stop) = PluginStopSignal::new();
    let bus = BroadcastBus::local(Some("shop".to_owned())).with_stop_token(stop);
    assert!(!bus.is_distributed());

    let mut sub_all = bus
        .subscribe::<CacheInvalidate>("cache", BroadcastSubscribeOptions::new().with_capacity(8));
    let mut sub_skip = bus.subscribe::<CacheInvalidate>(
        "cache",
        BroadcastSubscribeOptions::new()
            .with_skip_self(true)
            .with_capacity(8),
    );
    let mut sub_lag = bus
        .subscribe::<CacheInvalidate>("cache", BroadcastSubscribeOptions::new().with_capacity(2));
    let mut sub_raw = bus.subscribe_raw("binary", BroadcastSubscribeOptions::new());
    assert!(sub_all.wait_ready().await);
    assert_eq!(sub_all.channel(), "kxed:broadcast:shop:cache");

    for version in 1..=5_u64 {
        bus.publish(
            "cache",
            &CacheInvalidate {
                key: format!("sku:{version}"),
                version,
            },
        )
        .await
        .unwrap();
    }

    for version in 1..=5_u64 {
        let event = tokio::time::timeout(EVENT_LIMIT, sub_all.recv())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(
            event,
            BroadcastEvent::Message(CacheInvalidate {
                key: format!("sku:{version}"),
                version,
            })
        );
    }

    assert!(
        tokio::time::timeout(QUIET_WINDOW, sub_skip.recv())
            .await
            .is_err(),
        "skip_self subscriber must not receive messages published by the same bus"
    );

    let lagged = tokio::time::timeout(EVENT_LIMIT, sub_lag.recv())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(lagged, BroadcastEvent::Lagged(3));

    let bytes = vec![0x00, 0x01, 0xfe, 0xff];
    bus.publish_raw("binary", bytes.clone()).await.unwrap();
    let raw_event = tokio::time::timeout(EVENT_LIMIT, sub_raw.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(raw_event, BroadcastEvent::Message(bytes));
    assert!(sub_raw.recv_until(std::future::ready(())).await.is_none());

    // 非法 JSON 不应中断后续正常消息消费。
    bus.publish_raw("cache", b"not-json".to_vec())
        .await
        .unwrap();
    let bad = tokio::time::timeout(EVENT_LIMIT, sub_all.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(bad, Err(BroadcastError::Decode(_))));
    let recovered = CacheInvalidate {
        key: "sku:ok".to_owned(),
        version: 99,
    };
    bus.publish("cache", &recovered).await.unwrap();
    let ok = tokio::time::timeout(EVENT_LIMIT, sub_all.recv())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(ok, BroadcastEvent::Message(recovered));

    stop_signal.cancel();
    let ended = tokio::time::timeout(EVENT_LIMIT, sub_all.recv())
        .await
        .expect("PluginStopToken must wake and close local subscription");
    assert!(ended.is_none());
}

#[tokio::test]
async fn redis_worker_broadcasts_to_two_web_replicas_with_skip_self_and_reconnect() {
    let server = MockRedisPubsubServer::start().await;
    let (worker_pool, worker_conn) = connect_pool_with_reconnect(server.url()).await;
    let (web1_pool, web1_conn) = connect_pool_with_reconnect(server.url()).await;
    let (web2_pool, web2_conn) = connect_pool_with_reconnect(server.url()).await;

    let (stop_signal, stop) = PluginStopSignal::new();
    let worker_bus = BroadcastBus::from_pool(worker_pool.clone(), Some("shop".to_owned()));
    let web1_bus = BroadcastBus::from_pool(web1_pool.clone(), Some("shop".to_owned()))
        .with_stop_token(stop.clone());
    let web2_bus =
        BroadcastBus::from_pool(web2_pool.clone(), Some("shop".to_owned())).with_stop_token(stop);

    let opts = BroadcastSubscribeOptions::new()
        .with_skip_self(true)
        .with_reconnect_backoff(FAST_BACKOFF_MIN, FAST_BACKOFF_MAX);
    let mut web1_sub = web1_bus.subscribe::<CacheInvalidate>("cache", opts.clone());
    let mut web2_sub = web2_bus.subscribe::<CacheInvalidate>("cache", opts);

    assert!(
        tokio::time::timeout(EVENT_LIMIT, web1_sub.wait_ready())
            .await
            .unwrap()
    );
    assert!(
        tokio::time::timeout(EVENT_LIMIT, web2_sub.wait_ready())
            .await
            .unwrap()
    );
    tokio::time::timeout(
        EVENT_LIMIT,
        server.wait_for_subscribers("kxed:broadcast:shop:cache", 2),
    )
    .await
    .unwrap();

    // 1) worker -> 所有 web 副本全部收到实时消息。
    let first = CacheInvalidate {
        key: "product:42".to_owned(),
        version: 1,
    };
    worker_bus.publish("cache", &first).await.unwrap();
    for (label, sub) in [("web-1", &mut web1_sub), ("web-2", &mut web2_sub)] {
        let event = tokio::time::timeout(EVENT_LIMIT, sub.recv())
            .await
            .unwrap_or_else(|_| panic!("{label} timed out waiting for worker broadcast"))
            .unwrap()
            .unwrap();
        assert_eq!(event, BroadcastEvent::Message(first.clone()), "{label}");
    }

    // 2) web-1 发布消息：开启 skip_self 后，web-2 收到，web-1 不回环。
    let from_web1 = CacheInvalidate {
        key: "product:99".to_owned(),
        version: 2,
    };
    web1_bus.publish("cache", &from_web1).await.unwrap();
    let web2_event = tokio::time::timeout(EVENT_LIMIT, web2_sub.recv())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(web2_event, BroadcastEvent::Message(from_web1));
    assert!(
        tokio::time::timeout(QUIET_WINDOW, web1_sub.recv())
            .await
            .is_err(),
        "web-1 must skip its own published broadcast when skip_self is true"
    );

    // 3) 模拟 Redis 订阅连接闪断：两个 web 副本均自动重连重订、收到 Reconnected 并恢复收消息。
    server.disconnect_all_subscribers();
    for (label, sub) in [("web-1", &mut web1_sub), ("web-2", &mut web2_sub)] {
        let event = tokio::time::timeout(EVENT_LIMIT, sub.recv())
            .await
            .unwrap_or_else(|_| panic!("{label} timed out waiting for Reconnected"))
            .unwrap()
            .unwrap();
        assert_eq!(event, BroadcastEvent::Reconnected, "{label}");
    }

    let after_reconnect = CacheInvalidate {
        key: "product:42".to_owned(),
        version: 3,
    };
    worker_bus.publish("cache", &after_reconnect).await.unwrap();
    for (label, sub) in [("web-1", &mut web1_sub), ("web-2", &mut web2_sub)] {
        let event = tokio::time::timeout(EVENT_LIMIT, sub.recv())
            .await
            .unwrap_or_else(|_| panic!("{label} timed out waiting for post-reconnect message"))
            .unwrap()
            .unwrap();
        assert_eq!(
            event,
            BroadcastEvent::Message(after_reconnect.clone()),
            "{label}"
        );
    }

    // 4) 停机令牌触发后优雅关闭。
    stop_signal.cancel();
    assert!(
        tokio::time::timeout(EVENT_LIMIT, web1_sub.recv())
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        tokio::time::timeout(EVENT_LIMIT, web2_sub.recv())
            .await
            .unwrap()
            .is_none()
    );

    let _ = worker_pool.quit().await;
    let _ = web1_pool.quit().await;
    let _ = web2_pool.quit().await;
    worker_conn.abort();
    web1_conn.abort();
    web2_conn.abort();
}

#[tokio::test]
async fn redis_supervisor_rebuilds_connection_without_driver_reconnect_policy() {
    let server = MockRedisPubsubServer::start().await;
    let pub_pool = Pool::new(Config::from_url(server.url()).unwrap(), None, None, None, 1).unwrap();
    let pub_conn = pub_pool.connect();
    pub_pool.wait_for_connect().await.unwrap();

    // 订阅侧故意不配 fred ReconnectPolicy，验证外层监管循环接管重连并补发 Reconnected。
    let sub_pool = Pool::new(Config::from_url(server.url()).unwrap(), None, None, None, 1).unwrap();
    let sub_conn = sub_pool.connect();
    sub_pool.wait_for_connect().await.unwrap();

    let publisher = BroadcastBus::from_pool(pub_pool.clone(), Some("orders".to_owned()));
    let subscriber = BroadcastBus::from_pool(sub_pool.clone(), Some("orders".to_owned()));
    let mut sub = subscriber.subscribe::<CacheInvalidate>(
        "price",
        BroadcastSubscribeOptions::new().with_reconnect_backoff(FAST_BACKOFF_MIN, FAST_BACKOFF_MAX),
    );
    assert!(
        tokio::time::timeout(EVENT_LIMIT, sub.wait_ready())
            .await
            .unwrap()
    );

    server.disconnect_all_subscribers();
    let reconnected = tokio::time::timeout(EVENT_LIMIT, sub.recv())
        .await
        .expect("outer supervisor must rebuild closed subscriber connection")
        .unwrap()
        .unwrap();
    assert_eq!(reconnected, BroadcastEvent::Reconnected);

    let msg = CacheInvalidate {
        key: "sku:7".to_owned(),
        version: 10,
    };
    publisher.publish("price", &msg).await.unwrap();
    let received = tokio::time::timeout(EVENT_LIMIT, sub.recv())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(received, BroadcastEvent::Message(msg));

    sub.close();
    let _ = pub_pool.quit().await;
    let _ = sub_pool.quit().await;
    pub_conn.abort();
    sub_conn.abort();
}

#[tokio::test]
async fn redis_plugin_provides_broadcast_bus_for_local_and_redis_modes() {
    let mut local_app = PluginHarness::new()
        .plugin(RedisPlugin::new())
        .boot()
        .await
        .unwrap();
    let local_ctx = AppCtx::new(local_app.app_state());
    let local_bus = local_ctx.broadcast().unwrap();
    assert!(!local_bus.is_distributed());
    let mut sub =
        local_bus.subscribe::<CacheInvalidate>("events", BroadcastSubscribeOptions::new());
    let payload = CacheInvalidate {
        key: "local:1".to_owned(),
        version: 1,
    };
    local_bus.publish("events", &payload).await.unwrap();
    let got = tokio::time::timeout(EVENT_LIMIT, sub.recv())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(got, BroadcastEvent::Message(payload));
    local_app.shutdown().await.unwrap();

    let server = MockRedisPubsubServer::start().await;
    let mut redis_app = PluginHarness::new()
        .config_override("redis.url", server.url())
        .config_override("app.slug", "demo_app")
        .plugin(RedisPlugin::new())
        .boot()
        .await
        .unwrap();
    let redis_ctx = AppCtx::new(redis_app.app_state());
    let redis_bus = redis_ctx.broadcast().unwrap();
    assert!(redis_bus.is_distributed());
    assert_eq!(redis_bus.slug(), Some("demo_app"));
    let mut redis_sub =
        redis_bus.subscribe::<CacheInvalidate>("events", BroadcastSubscribeOptions::new());
    assert!(
        tokio::time::timeout(EVENT_LIMIT, redis_sub.wait_ready())
            .await
            .unwrap()
    );
    let msg = CacheInvalidate {
        key: "remote:1".to_owned(),
        version: 2,
    };
    redis_bus.publish("events", &msg).await.unwrap();
    let got = tokio::time::timeout(EVENT_LIMIT, redis_sub.recv())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(got, BroadcastEvent::Message(msg));
    redis_app.shutdown().await.unwrap();
}

#[tokio::test]
#[ignore = "needs KXED_TEST_REDIS_URL pointing to a real Redis/Valkey server"]
async fn real_redis_broadcast_fanout_and_skip_self() {
    let url = std::env::var("KXED_TEST_REDIS_URL")
        .unwrap_or_else(|_| "redis://127.0.0.1:6379".to_owned());
    let (worker_pool, worker_conn) = connect_pool_with_reconnect(&url).await;
    let (web1_pool, web1_conn) = connect_pool_with_reconnect(&url).await;
    let (web2_pool, web2_conn) = connect_pool_with_reconnect(&url).await;

    let slug = format!("broadcast_it_{}", std::process::id());
    let worker = BroadcastBus::from_pool(worker_pool.clone(), Some(slug.clone()));
    let web1 = BroadcastBus::from_pool(web1_pool.clone(), Some(slug.clone()));
    let web2 = BroadcastBus::from_pool(web2_pool.clone(), Some(slug));

    let opts = BroadcastSubscribeOptions::new().with_skip_self(true);
    let mut sub1 = web1.subscribe::<CacheInvalidate>("cache", opts.clone());
    let mut sub2 = web2.subscribe::<CacheInvalidate>("cache", opts);
    assert!(
        tokio::time::timeout(EVENT_LIMIT, sub1.wait_ready())
            .await
            .unwrap()
    );
    assert!(
        tokio::time::timeout(EVENT_LIMIT, sub2.wait_ready())
            .await
            .unwrap()
    );

    let msg = CacheInvalidate {
        key: "real:42".to_owned(),
        version: 7,
    };
    worker.publish("cache", &msg).await.unwrap();
    for sub in [&mut sub1, &mut sub2] {
        let event = tokio::time::timeout(EVENT_LIMIT, sub.recv())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(event, BroadcastEvent::Message(msg.clone()));
    }

    let self_msg = CacheInvalidate {
        key: "self:1".to_owned(),
        version: 8,
    };
    web1.publish("cache", &self_msg).await.unwrap();
    let web2_event = tokio::time::timeout(EVENT_LIMIT, sub2.recv())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(web2_event, BroadcastEvent::Message(self_msg));
    assert!(
        tokio::time::timeout(QUIET_WINDOW, sub1.recv())
            .await
            .is_err(),
        "real redis broadcast must honor skip_self"
    );

    sub1.close();
    sub2.close();
    let _ = worker_pool.quit().await;
    let _ = web1_pool.quit().await;
    let _ = web2_pool.quit().await;
    worker_conn.abort();
    web1_conn.abort();
    web2_conn.abort();
}
