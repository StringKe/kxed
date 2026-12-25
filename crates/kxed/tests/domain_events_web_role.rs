#![cfg(feature = "domain-events-mesh")]

use futures_util::future::BoxFuture;
use kxed::config::ConfigLoader;
use kxed::plugins::domain_events::{
    AppCtxDomainEvents, DomainEventEnvelope, DomainEventError, DomainEventTransport,
    DomainEventsConfig, DomainEventsPlugin, MESH_RPC_REPLAY, MESH_TOPIC_EVENT, OutboxMeta,
    ReplayReport, ReplayRequest,
};
use kxed::plugins::mesh::{AppCtxMesh, MeshConfig, MeshPeerConfig, MeshPlugin};
use kxed::prelude::*;
use kxed_core::SecretString;
use kxed_core::testing::{EVENT_LIMIT, PluginHarness};
use kxed_runtime::task::TaskDrainStatus;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Notify;

const PSK: &str = "0123456789abcdef0123456789abcdef";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct WebOrderCreated {
    order_id: String,
}

impl kxed::event::Event for WebOrderCreated {
    const NAME: &'static str = "web.orders.created";
}

struct RecordingTransport {
    delivered: Mutex<Vec<String>>,
}

impl RecordingTransport {
    fn new() -> Self {
        Self {
            delivered: Mutex::new(Vec::new()),
        }
    }

    fn count(&self) -> usize {
        self.delivered.lock().unwrap().len()
    }
}

impl DomainEventTransport for RecordingTransport {
    fn deliver<'a>(
        &'a self,
        envelope: &'a DomainEventEnvelope,
    ) -> BoxFuture<'a, Result<(), DomainEventError>> {
        Box::pin(async move {
            self.delivered
                .lock()
                .unwrap()
                .push(envelope.event_id.clone());
            Ok(())
        })
    }
}

fn mesh_cfg(instance_id: &str, peers: Vec<(&str, Vec<String>)>) -> MeshConfig {
    let mut cfg = MeshConfig::default();
    cfg.enabled = true;
    cfg.bind = peers.is_empty().then(|| "127.0.0.1:0".to_owned());
    cfg.psk = Some(SecretString::from(PSK.to_owned()));
    cfg.instance_id = Some(instance_id.to_owned());
    cfg.heartbeat_interval = Duration::from_millis(200);
    cfg.reconnect_backoff = Duration::from_millis(50);
    cfg.peers = peers
        .into_iter()
        .map(|(k, urls)| (k.to_owned(), MeshPeerConfig::new(urls)))
        .collect::<BTreeMap<_, _>>();
    cfg
}

async fn wait_for_peer(ctx: &AppCtx, slug: &str) {
    let deadline = Instant::now() + EVENT_LIMIT;
    loop {
        if ctx
            .mesh()
            .peers()
            .iter()
            .any(|p| p.slug == slug && !p.draining)
        {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for mesh peer `{slug}`"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn http_call(addr: SocketAddr, method: &str, path: &str) -> (u16, String) {
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let req = format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.unwrap();
    let text = String::from_utf8_lossy(&buf);
    let status: u16 = text
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let body = text
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.to_owned())
        .unwrap_or_default();
    (status, body)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn web_role_registers_mesh_handlers_receives_events_and_skips_relay() {
    let received = Arc::new(Mutex::new(Vec::<String>::new()));
    let received_notify = Arc::new(Notify::new());
    let rec_ref = Arc::clone(&received);
    let notify_ref = Arc::clone(&received_notify);
    let outbound_transport = Arc::new(RecordingTransport::new());

    let mut domain_cfg = DomainEventsConfig::default();
    domain_cfg.enabled = true;
    domain_cfg.poll_interval = Duration::from_millis(20);

    let loader = ConfigLoader::testing()
        .with_override("app.slug", "gw_web")
        .unwrap()
        .with_override("server.role", "web")
        .unwrap()
        .with_override("fabric.allow_process_local", vec!["domain_events"])
        .unwrap()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.management.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.shutdown.drain_delay", "0s")
        .unwrap();

    let web_app = App::new()
        .without_logging()
        .config(loader)
        .plugin(MeshPlugin::new().with_config(mesh_cfg("gw_web_1", vec![])))
        .plugin(
            DomainEventsPlugin::new("gw_web")
                .with_config(domain_cfg)
                .with_transport(Arc::clone(&outbound_transport) as Arc<dyn DomainEventTransport>)
                .with_route("web.orders.created", "web-consumer", "gw_sender")
                .with_subscribe::<WebOrderCreated, _, _>("web-consumer", move |evt, _env| {
                    let rec = Arc::clone(&rec_ref);
                    let notify = Arc::clone(&notify_ref);
                    async move {
                        rec.lock().unwrap().push(evt.order_id);
                        notify.notify_waiters();
                        Ok(())
                    }
                }),
        )
        .start()
        .await
        .expect("start web role app with MeshPlugin and DomainEventsPlugin");

    let web_addr = web_app
        .mesh_addr()
        .expect("web role app must bind independent mesh listener");

    // 1. 在 role=web 进程写入 Outbox 后等待多个 poll_interval，确认 domain-events-relay 未启动。
    web_app
        .app()
        .domain_events()
        .emit_with(
            &WebOrderCreated {
                order_id: "ord-web-outbox-1".to_owned(),
            },
            OutboxMeta {
                event_id: Some("evt-web-outbox-1".to_owned()),
                occurred_at_ms: Some(10_000),
                ..Default::default()
            },
        )
        .await
        .expect("emit on web");
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(
        outbound_transport.count(),
        0,
        "role=web must NOT start domain-events-relay background worker"
    );

    // 2. 启动对端 Mesh peer 连接 role=web，发送入站 MESH_TOPIC_EVENT 与 MESH_RPC_REPLAY。
    let peer_harness = PluginHarness::new()
        .config_override("app.slug", "gw_sender")
        .plugin(MeshPlugin::new().with_config(mesh_cfg(
            "gw_sender_1",
            vec![("gw_web", vec![format!("ws://{web_addr}/_mesh/v1")])],
        )))
        .boot()
        .await
        .expect("boot sender mesh harness");
    let peer_ctx = AppCtx::new(peer_harness.app_state());
    wait_for_peer(&peer_ctx, "gw_web").await;

    let inbound = DomainEventEnvelope {
        event_id: "evt-from-sender-1".to_owned(),
        source_service: "gw_sender".to_owned(),
        event_name: "web.orders.created".to_owned(),
        schema_version: 1,
        idempotency_key: "evt-from-sender-1".to_owned(),
        partition_key: "p1".to_owned(),
        entity_key: None,
        payload_json: serde_json::to_string(&WebOrderCreated {
            order_id: "ord-inbound-42".to_owned(),
        })
        .unwrap(),
        occurred_at_ms: 10_001,
        source_updated_at_ms: 10_001,
        target_consumer_group: Some("web-consumer".to_owned()),
        replay: false,
        force_override: false,
        request_id: None,
        traceparent: None,
    };
    peer_ctx
        .mesh()
        .peer("gw_web")
        .notify_ack(MESH_TOPIC_EVENT, &inbound)
        .await
        .expect("role=web must register MESH_TOPIC_EVENT handler and ack inbound domain event");

    tokio::time::timeout(EVENT_LIMIT, async {
        while received.lock().unwrap().is_empty() {
            received_notify.notified().await;
        }
    })
    .await
    .expect("subscriber on web role must receive event");
    assert_eq!(*received.lock().unwrap(), vec!["ord-inbound-42".to_owned()]);

    // 3. 验证 MESH_RPC_REPLAY 在 role=web 上同样已注册并可响应重放请求；
    // 因 role=web 未起 relay，原 Outbox 记录仍为 Pending（未 Sent），故首次 matched == 0；
    // 手动触发一轮 drain_once_at 后再调 MESH_RPC_REPLAY，验证重放链路完整可用。
    let replay_req = ReplayRequest {
        event_name: "web.orders.created".to_owned(),
        consumer_group: "web-consumer".to_owned(),
        from_occurred_at_ms: Some(9_000),
        to_occurred_at_ms: Some(11_000),
        limit: Some(10),
    };
    let replay_before: ReplayReport = peer_ctx
        .mesh()
        .peer("gw_web")
        .call(MESH_RPC_REPLAY, &replay_req)
        .await
        .expect("role=web must register MESH_RPC_REPLAY handler");
    assert_eq!(replay_before.matched, 0);

    let tick = web_app
        .app()
        .domain_events()
        .drain_once_at(kxed::utils::time::now_unix_ms_i64() + 10_000)
        .await
        .expect("manual drain_once_at");
    assert_eq!(tick.sent, 1);
    let replay_after: ReplayReport = peer_ctx
        .mesh()
        .peer("gw_web")
        .call(MESH_RPC_REPLAY, &replay_req)
        .await
        .expect("MESH_RPC_REPLAY after manual drain");
    assert_eq!(replay_after.matched, 1);
    assert_eq!(replay_after.delivered, 1);

    let mut peer_harness = peer_harness;
    peer_harness.shutdown().await.expect("shutdown peer");
    web_app.shutdown().await.expect("shutdown web app");
}

struct BlockingFirstTransport {
    first_entered: Arc<Notify>,
    release_first: Arc<Notify>,
    delivered: Arc<Mutex<Vec<String>>>,
    delivered_notify: Arc<Notify>,
    calls: AtomicUsize,
}

impl DomainEventTransport for BlockingFirstTransport {
    fn deliver<'a>(
        &'a self,
        envelope: &'a DomainEventEnvelope,
    ) -> BoxFuture<'a, Result<(), DomainEventError>> {
        Box::pin(async move {
            let n = self.calls.fetch_add(1, Ordering::AcqRel);
            if n == 0 {
                self.first_entered.notify_waiters();
                self.release_first.notified().await;
            }
            self.delivered
                .lock()
                .unwrap()
                .push(envelope.event_id.clone());
            self.delivered_notify.notify_waiters();
            Ok(())
        })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn domain_events_relay_respects_drain_tasks_pause_inflight_and_resume() {
    let first_entered = Arc::new(Notify::new());
    let release_first = Arc::new(Notify::new());
    let delivered = Arc::new(Mutex::new(Vec::<String>::new()));
    let delivered_notify = Arc::new(Notify::new());

    let transport = Arc::new(BlockingFirstTransport {
        first_entered: Arc::clone(&first_entered),
        release_first: Arc::clone(&release_first),
        delivered: Arc::clone(&delivered),
        delivered_notify: Arc::clone(&delivered_notify),
        calls: AtomicUsize::new(0),
    });

    let mut cfg = DomainEventsConfig::default();
    cfg.enabled = true;
    cfg.poll_interval = Duration::from_millis(20);

    let loader = ConfigLoader::testing()
        .with_override("server.role", "worker")
        .unwrap()
        .with_override("fabric.allow_process_local", vec!["domain_events"])
        .unwrap()
        .with_override("server.management.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.shutdown.drain_delay", "0s")
        .unwrap();

    let running = App::new()
        .without_logging()
        .config(loader)
        .plugin(
            DomainEventsPlugin::new("gw-relay")
                .with_config(cfg)
                .with_transport(transport as Arc<dyn DomainEventTransport>),
        )
        .start()
        .await
        .expect("start worker app with DomainEventsPlugin");

    let mgmt_addr = running.management_addr().expect("mgmt addr");
    let svc = running.app().domain_events();

    let entered = first_entered.notified();
    tokio::pin!(entered);
    entered.as_mut().enable();
    svc.emit_with(
        &WebOrderCreated {
            order_id: "ord-1".to_owned(),
        },
        OutboxMeta {
            event_id: Some("evt-relay-1".to_owned()),
            ..Default::default()
        },
    )
    .await
    .expect("emit evt 1");

    tokio::time::timeout(EVENT_LIMIT, entered)
        .await
        .expect("relay entered deliver for evt 1");

    // 1. 投递进行中：GET /drain/tasks 必须显示 in_flight >= 1。
    let (status, body) = http_call(mgmt_addr, "GET", "/drain/tasks").await;
    assert_eq!(status, 200);
    let snap: TaskDrainStatus = serde_json::from_str(&body).unwrap();
    assert!(!snap.draining);
    assert!(snap.in_flight >= 1, "expected in_flight >= 1, got {snap:?}");

    // 2. POST /drain/tasks 触发暂停：draining=true 且当前批次未完前 in_flight >= 1。
    let (status, body) = http_call(mgmt_addr, "POST", "/drain/tasks").await;
    assert_eq!(status, 200);
    let paused: TaskDrainStatus = serde_json::from_str(&body).unwrap();
    assert!(paused.draining);
    assert!(paused.in_flight >= 1);

    // 暂停期间再写入第 2 条事件，并放行第 1 条投递完成。
    svc.emit_with(
        &WebOrderCreated {
            order_id: "ord-2".to_owned(),
        },
        OutboxMeta {
            event_id: Some("evt-relay-2".to_owned()),
            ..Default::default()
        },
    )
    .await
    .expect("emit evt 2");
    release_first.notify_waiters();

    // 等待第 1 轮完成且 in_flight 归零。
    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let (status, body) = http_call(mgmt_addr, "GET", "/drain/tasks").await;
            assert_eq!(status, 200);
            let snap: TaskDrainStatus = serde_json::from_str(&body).unwrap();
            if snap.draining && snap.in_flight == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("relay batch must drop guard and return in_flight=0");

    // 暂停期间第 2 条事件不得被投递。
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(
        *delivered.lock().unwrap(),
        vec!["evt-relay-1".to_owned()],
        "paused relay must not claim or deliver new outbox events"
    );

    // 3. DELETE /drain/tasks 恢复后，relay 立即唤醒并投递第 2 条事件。
    let (status, body) = http_call(mgmt_addr, "DELETE", "/drain/tasks").await;
    assert_eq!(status, 200);
    let resumed: TaskDrainStatus = serde_json::from_str(&body).unwrap();
    assert!(!resumed.draining);

    tokio::time::timeout(EVENT_LIMIT, async {
        while delivered.lock().unwrap().len() < 2 {
            delivered_notify.notified().await;
        }
    })
    .await
    .expect("relay must resume and deliver evt-relay-2 after DELETE /drain/tasks");
    assert_eq!(
        *delivered.lock().unwrap(),
        vec!["evt-relay-1".to_owned(), "evt-relay-2".to_owned()]
    );

    running.shutdown().await.expect("shutdown worker app");
}
