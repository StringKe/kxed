//! 场景 C：真实三进程 `web`（HTTP+Mesh）+ `worker`（SQL Outbox Relay + `/drain/tasks`）+ `peer` 双向投递与幂等消费。

use crate::support::{
    ADDR_FILE_ENV, EVENT_LIMIT, POLL_INTERVAL, SHORT_QUIET_WINDOW, append_event, http_request,
    read_events, spawn_service_process, sqlite_url, wait_until,
};
use kxed::event::Event;
use kxed::plugins::domain_events::{
    AppCtxDomainEvents, DomainEventEnvelope, DomainEventsConfig, DomainEventsPlugin,
    MESH_TOPIC_EVENT, OutboxMeta,
};
use kxed::plugins::mesh::{AppCtxMesh, MeshConfig, MeshPeerConfig, MeshPlugin};
use kxed::plugins::seaorm::{MigrationLock, SeaOrmPlugin};
use kxed::prelude::*;
use kxed_core::SecretString;
use kxed_runtime::task::TaskDrainStatus;
use std::collections::BTreeMap;
use std::path::PathBuf;

const CHILD_ENTRY: &str = "domain_events_mesh::child_domain_node";
const KIND_ENV: &str = "KXED_TEST_DE_KIND";
const DB_ENV: &str = "KXED_TEST_DE_DB_URL";
const TASKS_DB_ENV: &str = "KXED_TEST_DE_TASKS_URL";
const LOG_ENV: &str = "KXED_TEST_DE_EVENT_LOG";
const TARGET_MESH_ENV: &str = "KXED_TEST_DE_TARGET_MESH";
const PSK: &str = "role-split-mesh-psk-0123456789abcdef";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct CrossOrderEvent {
    order_id: String,
}

impl kxed::event::Event for CrossOrderEvent {
    const NAME: &'static str = "role_split.orders.created";
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct PeerAckEvent {
    receipt_id: String,
}

impl kxed::event::Event for PeerAckEvent {
    const NAME: &'static str = "role_split.peer.ack";
}

fn mesh_config(
    instance_id: &str,
    bind: Option<&str>,
    peers: Vec<(&str, Vec<String>)>,
) -> MeshConfig {
    let mut cfg = MeshConfig::default();
    cfg.enabled = true;
    cfg.bind = bind.map(str::to_owned);
    cfg.psk = Some(SecretString::from(PSK.to_owned()));
    cfg.instance_id = Some(instance_id.to_owned());
    cfg.heartbeat_interval = std::time::Duration::from_millis(200);
    cfg.reconnect_backoff = std::time::Duration::from_millis(50);
    cfg.peers = peers
        .into_iter()
        .map(|(slug, urls)| (slug.to_owned(), MeshPeerConfig::new(urls)))
        .collect::<BTreeMap<_, _>>();
    cfg
}

async fn emit_outbox(
    ctx: AppCtx,
    Path((order_id, event_id)): Path<(String, String)>,
) -> Result<&'static str, AppErr> {
    ctx.domain_events()
        .emit_with(
            &CrossOrderEvent { order_id },
            OutboxMeta {
                event_id: Some(event_id),
                ..Default::default()
            },
        )
        .await
        .map_err(|err| AppErr::internal(err.to_string()))?;
    Ok("queued")
}

async fn push_inbound_to_web(
    ctx: AppCtx,
    Path((receipt_id, event_id)): Path<(String, String)>,
) -> Result<&'static str, AppErr> {
    let env = DomainEventEnvelope {
        event_id: event_id.clone(),
        source_service: "peer_svc".to_owned(),
        event_name: PeerAckEvent::NAME.to_owned(),
        schema_version: 1,
        idempotency_key: event_id,
        partition_key: "p1".to_owned(),
        entity_key: None,
        payload_json: serde_json::to_string(&PeerAckEvent { receipt_id }).unwrap(),
        occurred_at_ms: kxed::utils::time::now_unix_ms_i64(),
        source_updated_at_ms: kxed::utils::time::now_unix_ms_i64(),
        target_consumer_group: Some("web-ack-consumer".to_owned()),
        replay: false,
        force_override: false,
        request_id: None,
        traceparent: None,
    };
    ctx.mesh()
        .peer("app_svc")
        .instance("app_web_1")
        .notify_ack(MESH_TOPIC_EVENT, &env)
        .await
        .map_err(|err| AppErr::internal(err.to_string()))?;
    Ok("pushed")
}

async fn mesh_peer_ready(ctx: AppCtx, Path(slug): Path<String>) -> Result<&'static str, AppErr> {
    let online = ctx
        .mesh()
        .peers()
        .iter()
        .any(|peer| peer.slug == slug && !peer.draining);
    if online {
        Ok("ready")
    } else {
        Err(AppErr::new(
            kxed::axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "peer offline",
        ))
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "child process entry for role_split_processes domain_events_mesh scenario"]
async fn child_domain_node() {
    let kind = std::env::var(KIND_ENV).expect("KIND_ENV");
    let db_url = std::env::var(DB_ENV).expect("DB_ENV");
    let tasks_url = std::env::var(TASKS_DB_ENV).expect("TASKS_DB_ENV");
    let addr_file = std::env::var(ADDR_FILE_ENV).expect("ADDR_FILE_ENV");
    let log_path = PathBuf::from(std::env::var(LOG_ENV).expect("LOG_ENV"));
    let target_mesh = std::env::var(TARGET_MESH_ENV).ok();

    let (role, slug, mesh_cfg, domain_plugin) = match kind.as_str() {
        "web" => {
            let log_ref = log_path.clone();
            let mut de_cfg = DomainEventsConfig::default();
            de_cfg.enabled = true;
            de_cfg.poll_interval = std::time::Duration::from_millis(20);
            let plugin = DomainEventsPlugin::new("app_svc")
                .with_config(de_cfg)
                .with_route(CrossOrderEvent::NAME, "peer-order-consumer", "peer_svc")
                .with_subscribe::<PeerAckEvent, _, _>("web-ack-consumer", move |evt, _env| {
                    let log = log_ref.clone();
                    async move {
                        append_event(
                            &log,
                            &format!("web_consumed {} {}", evt.receipt_id, std::process::id()),
                        );
                        Ok(())
                    }
                });
            (
                "web",
                "app_svc",
                mesh_config("app_web_1", Some("127.0.0.1:0"), vec![]),
                plugin,
            )
        }
        "worker" => {
            let peer_ws = format!(
                "ws://{}/_mesh/v1",
                target_mesh.expect("worker needs peer mesh addr")
            );
            let mut de_cfg = DomainEventsConfig::default();
            de_cfg.enabled = true;
            de_cfg.poll_interval = std::time::Duration::from_millis(20);
            let plugin = DomainEventsPlugin::new("app_svc")
                .with_config(de_cfg)
                .with_route(CrossOrderEvent::NAME, "peer-order-consumer", "peer_svc");
            // 故意保留 mesh.bind，同时验证 role=worker 默认 listen_in_worker=false 不会绑定但仍能出站拨号。
            (
                "worker",
                "app_svc",
                mesh_config(
                    "app_worker_1",
                    Some("127.0.0.1:0"),
                    vec![("peer_svc", vec![peer_ws])],
                ),
                plugin,
            )
        }
        "peer" => {
            let web_ws = format!(
                "ws://{}/_mesh/v1",
                target_mesh.expect("peer needs web mesh addr")
            );
            let log_ref = log_path.clone();
            let mut de_cfg = DomainEventsConfig::default();
            de_cfg.enabled = true;
            de_cfg.poll_interval = std::time::Duration::from_millis(20);
            let plugin = DomainEventsPlugin::new("peer_svc")
                .with_config(de_cfg)
                .with_subscribe::<CrossOrderEvent, _, _>(
                    "peer-order-consumer",
                    move |evt, _env| {
                        let log = log_ref.clone();
                        async move {
                            append_event(
                                &log,
                                &format!("peer_received {} {}", evt.order_id, std::process::id()),
                            );
                            Ok(())
                        }
                    },
                );
            (
                "all",
                "peer_svc",
                mesh_config(
                    "peer_1",
                    Some("127.0.0.1:0"),
                    vec![("app_svc", vec![web_ws])],
                ),
                plugin,
            )
        }
        other => panic!("unknown domain node kind: {other}"),
    };

    let loader = ConfigLoader::testing()
        .with_override("app.slug", slug)
        .unwrap()
        .with_override("server.role", role)
        .unwrap()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.management.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.addr_file", addr_file.as_str())
        .unwrap()
        .with_override("server.shutdown.drain_delay", "0s")
        .unwrap()
        .with_override("database.url", db_url.as_str())
        .unwrap()
        .with_override("tasks.storage.url", tasks_url.as_str())
        .unwrap();

    App::new()
        .without_logging()
        .config(loader)
        .plugin(
            SeaOrmPlugin::new()
                .with_auto_migrate(MigrationLock::new(format!("role_split_de_{slug}"))),
        )
        .plugin(MeshPlugin::new().with_config(mesh_cfg))
        .plugin(domain_plugin)
        .routes(|router| {
            router
                .post("/emit/{order_id}/{event_id}", emit_outbox)
                .post("/push-web/{receipt_id}/{event_id}", push_inbound_to_web)
                .get("/mesh-ready/{slug}", mesh_peer_ready);
        })
        .run()
        .await
        .expect("child domain node run");
}

async fn wait_mesh_peer_online(http_addr: std::net::SocketAddr, peer_slug: &str) {
    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let resp = http_request(
                http_addr,
                "GET",
                &format!("/mesh-ready/{peer_slug}"),
                None,
                None,
            )
            .await;
            if resp.status == 200 {
                return;
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("mesh peer `{peer_slug}` never became ready on {http_addr}"));
}

/// 场景 C：真实三进程 `web` + `worker` + `peer` 跨进程 Outbox 投递、`/drain/tasks` 暂停与恢复、以及 `peer -> web` 入站幂等消费。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scenario_c_cross_process_domain_events_mesh_and_drain_tasks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let app_db = dir.path().join("app_domain.sqlite");
    let app_tasks = dir.path().join("app_tasks.sqlite");
    let peer_db = dir.path().join("peer_domain.sqlite");
    let peer_tasks = dir.path().join("peer_tasks.sqlite");
    let log = dir.path().join("domain_events.log");

    // 1. 启动 `web`（监听 HTTP + Mesh，完成共享库迁移）与 `peer`（监听 Mesh 并拨号 `web`）。
    let web = spawn_service_process(
        CHILD_ENTRY,
        "de-web",
        dir.path(),
        &[
            (KIND_ENV, "web".to_owned()),
            (DB_ENV, sqlite_url(&app_db)),
            (TASKS_DB_ENV, sqlite_url(&app_tasks)),
            (LOG_ENV, log.display().to_string()),
        ],
    )
    .await;
    let web_mesh = web.mesh().expect("web must bind independent mesh listener");

    let peer = spawn_service_process(
        CHILD_ENTRY,
        "de-peer",
        dir.path(),
        &[
            (KIND_ENV, "peer".to_owned()),
            (DB_ENV, sqlite_url(&peer_db)),
            (TASKS_DB_ENV, sqlite_url(&peer_tasks)),
            (LOG_ENV, log.display().to_string()),
            (TARGET_MESH_ENV, web_mesh.to_string()),
        ],
    )
    .await;
    let peer_mesh = peer.mesh().expect("peer must bind mesh listener");
    wait_mesh_peer_online(peer.http(), "app_svc").await;

    // 2. 启动 `worker`（共享 app SQLite，跑 Outbox Relay 拨号 `peer`，不绑定入站 Mesh 监听）。
    let worker = spawn_service_process(
        CHILD_ENTRY,
        "de-worker",
        dir.path(),
        &[
            (KIND_ENV, "worker".to_owned()),
            (DB_ENV, sqlite_url(&app_db)),
            (TASKS_DB_ENV, sqlite_url(&app_tasks)),
            (LOG_ENV, log.display().to_string()),
            (TARGET_MESH_ENV, peer_mesh.to_string()),
        ],
    )
    .await;
    assert!(
        worker.mesh().is_none(),
        "role=worker with default listen_in_worker=false must not bind mesh listener"
    );
    let worker_mgmt = worker.management().expect("worker management port");

    // 3. `web` 写入 SQL Outbox -> `worker` 投递到 `peer`。
    let emit1 = http_request(web.http(), "POST", "/emit/ord-1/evt-1", None, None).await;
    assert_eq!(emit1.status, 200, "emit ord-1: {}", emit1.body);
    let peer_pid = peer.pid();
    wait_until("peer receives ord-1 via worker relay", || {
        read_events(&log)
            .iter()
            .any(|line| line == &format!("peer_received ord-1 {peer_pid}"))
    })
    .await;

    // 4. 对 `worker` 管理端口调 `POST /drain/tasks` 暂停并等待 in_flight 归零。
    let pause = http_request(worker_mgmt, "POST", "/drain/tasks", None, None).await;
    assert_eq!(pause.status, 200, "POST /drain/tasks: {}", pause.body);
    let paused: TaskDrainStatus = serde_json::from_str(&pause.body).expect("drain status json");
    assert!(paused.draining);

    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let snap = http_request(worker_mgmt, "GET", "/drain/tasks", None, None).await;
            assert_eq!(snap.status, 200);
            let parsed: TaskDrainStatus = serde_json::from_str(&snap.body).unwrap();
            if parsed.draining && parsed.in_flight == 0 {
                break;
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
    })
    .await
    .expect("worker in_flight must reach 0");

    // 5. 暂停期间 `web` 写入第 2 条 Outbox 事件，确认静默窗口内不被 `worker` 投递。
    let emit2 = http_request(web.http(), "POST", "/emit/ord-2/evt-2", None, None).await;
    assert_eq!(emit2.status, 200, "emit ord-2: {}", emit2.body);
    tokio::time::sleep(SHORT_QUIET_WINDOW).await;
    assert!(
        !read_events(&log)
            .iter()
            .any(|line| line.starts_with("peer_received ord-2 ")),
        "paused worker must not deliver ord-2; log={:?}",
        read_events(&log)
    );

    // 6. `DELETE /drain/tasks` 恢复后立即投递 `ord-2`。
    let resume = http_request(worker_mgmt, "DELETE", "/drain/tasks", None, None).await;
    assert_eq!(resume.status, 200, "DELETE /drain/tasks: {}", resume.body);
    let resumed: TaskDrainStatus = serde_json::from_str(&resume.body).unwrap();
    assert!(!resumed.draining);
    wait_until("peer receives ord-2 after DELETE /drain/tasks", || {
        read_events(&log)
            .iter()
            .any(|line| line == &format!("peer_received ord-2 {peer_pid}"))
    })
    .await;

    // 7. `peer` 连续两次推送同一 `event_id` 的入站领域事件直达 `web` 进程，验证 SQL Inbox 幂等消费仅执行 1 次。
    for attempt in 1..=2 {
        let push = http_request(
            peer.http(),
            "POST",
            "/push-web/rcpt-42/evt-inbound-42",
            None,
            None,
        )
        .await;
        assert_eq!(
            push.status, 200,
            "inbound push attempt {attempt}: {}",
            push.body
        );
    }
    let web_pid = web.pid();
    wait_until("web consumes inbound event", || {
        read_events(&log)
            .iter()
            .any(|line| line == &format!("web_consumed rcpt-42 {web_pid}"))
    })
    .await;
    tokio::time::sleep(SHORT_QUIET_WINDOW).await;
    let consumed_count = read_events(&log)
        .iter()
        .filter(|line| line.starts_with("web_consumed rcpt-42 "))
        .count();
    assert_eq!(
        consumed_count,
        1,
        "inbound duplicate event must be idempotently consumed strictly once on web; log={:?}",
        read_events(&log)
    );

    worker.stop_gracefully().await;
    peer.stop_gracefully().await;
    web.stop_gracefully().await;
}
