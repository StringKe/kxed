use super::super::attach::{CurrentPage, PumpDeps};
use super::super::{ForwardFailure, LcHeader, LcOp, LcReply, LivecellForward};
use super::push_pump;
use crate::livecell::mesh::scripted::ScriptedMesh;
use crate::livecell::mesh::{LivecellMesh, LocalLivecellMesh, MeshAskError, MeshInbound, OwnerId};
use crate::livecell::metrics::LivecellMetrics;
use bytes::Bytes;
use kxed_livecell::{
    ComponentEvent, ConnectOutcome, Effect, EventCtx, Layout, LiveComponent, LiveResult,
    LivecellRuntime, MountCtx, RenderCtx, RenderSink, Viewer,
};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;

fn forward(max_channels: usize) -> LivecellForward {
    LivecellForward::new(
        Arc::new(LocalLivecellMesh::new()),
        Arc::new(LivecellRuntime::default()),
        Layout::new(),
        Duration::from_secs(1),
        Duration::from_secs(1),
        4,
        1024 * 1024,
        8,
        32,
        Default::default(),
        max_channels,
        8,
        Duration::from_secs(30),
    )
}

fn sample(metrics: &str, series: &str) -> Option<u64> {
    let prefix = format!("{series} ");
    metrics
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .and_then(|value| value.parse().ok())
}

fn count(metrics: &str, op: &str, outcome: &str) -> Option<u64> {
    sample(
        metrics,
        &format!("kxed_livecell_forward_total{{operation=\"{op}\",outcome=\"{outcome}\"}}"),
    )
}

struct Room;

impl LiveComponent for Room {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        ctx.subscribe("room");
        Ok(())
    }

    async fn event(&mut self, _event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_escaped("room");
    }
}

/// owner 对一条非法 HTTP 转发消息给出 400 是业务结论：只进 owner 侧 family 且归为 ok，记成接入侧 busy 会导致失败率告警误报。
#[tokio::test]
async fn an_owner_side_client_error_is_an_owner_ok_not_an_ingress_busy() {
    let forward = forward(4);
    let header = LcHeader::from_viewer([0; 8], LcOp::Message, &Viewer::anonymous())
        .encode()
        .unwrap();
    let payload = Bytes::from_static(br#"{"session":null,"body":{}}"#);
    let inbound = Arc::new(forward.inbound());
    let reply = inbound
        .on_ask_parts(MeshInbound::new(Some(OwnerId::new(1)), header, payload))
        .await
        .expect("owner replies with an inline verdict");
    let (reply, _) = reply.into_parts();
    assert!(matches!(
        LcReply::decode(&reply).unwrap(),
        LcReply::Inline {
            http_status: 400,
            ..
        }
    ));

    let metrics = forward.render_metrics();
    let owner = |outcome: &str| {
        sample(
            &metrics,
            &format!(
                "kxed_livecell_forward_owner_total{{operation=\"message\",outcome=\"{outcome}\"}}"
            ),
        )
    };
    assert_eq!(owner("ok"), Some(1), "{metrics}");
    assert_eq!(owner("busy"), Some(0), "{metrics}");
    assert_eq!(count(&metrics, "message", "ok"), Some(0), "{metrics}");
    assert_eq!(count(&metrics, "message", "busy"), Some(0), "{metrics}");
}

/// 按 session tag 转发到 owner 的重挂只在 owner 上执行：结果必须计入 remount_total，供量化滚动发布期间的恢复成功率。
#[tokio::test]
async fn a_forwarded_remount_is_counted_on_the_owner() {
    let forward = forward(4);
    let header = LcHeader::from_viewer([0; 8], LcOp::Message, &Viewer::anonymous())
        .encode()
        .unwrap();
    let remount = serde_json::json!({
        "version": 1, "kind": "remount", "event_id": "e1", "target": "/", "revision": 0,
        "page": "1".repeat(32), "connection": "2".repeat(32), "csrf": "3".repeat(32),
    });
    let payload = serde_json::to_vec(&serde_json::json!({"session": null, "body": remount}));
    let inbound = Arc::new(forward.inbound());
    inbound
        .on_ask_parts(MeshInbound::new(
            Some(OwnerId::new(1)),
            header,
            Bytes::from(payload.unwrap()),
        ))
        .await
        .expect("owner replies with an inline verdict");
    let metrics = forward.render_metrics();
    assert_eq!(
        sample(&metrics, "kxed_livecell_remount_total{outcome=\"invalid\"}"),
        Some(1),
        "{metrics}"
    );
}

/// 已附着在 `/room`（订阅 `room`）上的代理连接的推送泵，回推经 `mesh`、配额为 `budget`。
async fn room_pump(
    mesh: Arc<dyn LivecellMesh>,
    budget: Arc<Semaphore>,
) -> (
    Arc<LivecellRuntime>,
    Arc<LivecellMetrics>,
    tokio::task::JoinHandle<()>,
) {
    let runtime = Arc::new(LivecellRuntime::default());
    runtime.page("/room", || Room).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/room", None, viewer.clone()).await.unwrap();
    let connect = serde_json::json!({
        "version": 1, "kind": "connect", "event_id": "connect", "target": "connect", "revision": 0,
        "page": mounted.page, "connection": mounted.connection, "csrf": mounted.csrf,
    });
    let message = runtime
        .decode_message(connect.to_string().as_bytes())
        .unwrap();
    let ConnectOutcome::Attached(connected) = runtime.connect(message, &viewer).await.unwrap()
    else {
        panic!("the live page attaches");
    };
    let metrics = Arc::new(LivecellMetrics::new());
    let pump = tokio::spawn(push_pump(PumpDeps {
        runtime: runtime.clone(),
        mesh,
        epoch: [0; 8],
        target: OwnerId::new(1),
        channel: 1,
        session: connected.session.clone(),
        current_page: Arc::new(CurrentPage::new(connected.page.clone())),
        viewer,
        receiver: connected.receiver,
        budget,
        metrics: metrics.clone(),
    }));
    (runtime, metrics, pump)
}

async fn ping(runtime: &LivecellRuntime) {
    let effect = Effect::Event {
        name: "ping".to_string(),
        payload: serde_json::json!({}),
    };
    runtime.broadcast("room", effect).await.unwrap();
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    while !done() {
        assert!(tokio::time::Instant::now() < deadline, "{what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// 回推 tell 被拒时整条推送丢失，浏览器收不到新状态：必须留下按原因区分的计数。
#[tokio::test]
async fn a_push_the_mesh_rejects_is_counted_as_dropped() {
    let mesh: Arc<dyn LivecellMesh> = Arc::new(LocalLivecellMesh::new());
    let (runtime, metrics, pump) = room_pump(mesh, Arc::new(Semaphore::new(4))).await;
    ping(&runtime).await;
    let series = "kxed_livecell_push_drop_total{reason=\"tell\"}";
    until(series, || sample(&metrics.render(), series) == Some(1)).await;
    pump.abort();
}

/// 丢掉的推送之后不再有推送时，浏览器也要在有限时间内收到 lagged，否则它不知道错过了状态。
#[tokio::test]
async fn a_forward_push_dropped_for_budget_is_followed_by_lagged_without_another_push() {
    let mesh = ScriptedMesh::new(OwnerId::new(2), vec![OwnerId::new(1), OwnerId::new(2)]);
    let budget = Arc::new(Semaphore::new(0));
    let (runtime, metrics, pump) = room_pump(mesh.clone(), budget.clone()).await;
    ping(&runtime).await;
    let series = "kxed_livecell_push_drop_total{reason=\"budget\"}";
    until(series, || sample(&metrics.render(), series) == Some(1)).await;
    assert!(mesh.take_tells().is_empty());

    budget.add_permits(1);
    let mut told = Vec::new();
    until("no topic_lagged frame was told", || {
        told.extend(mesh.take_tells());
        told.iter()
            .any(|(_, _, payload)| String::from_utf8_lossy(payload).contains("topic_lagged"))
    })
    .await;
    pump.abort();
}

/// 通道表满时浏览器连接只能被关闭：没有计数，运维在 /metrics 上看不到任何拒绝。
#[test]
fn a_full_proxy_channel_table_is_counted_as_overloaded() {
    let forward = forward(1);
    let _held = forward.open_channel().expect("first channel");
    assert!(forward.open_channel().is_none());
    assert_eq!(
        count(&forward.render_metrics(), "connect", "overloaded"),
        Some(1)
    );
}

fn other_version(op: LcOp) -> Bytes {
    let header = LcHeader::from_viewer([7; 8], op, &Viewer::anonymous())
        .encode()
        .expect("header");
    let text = std::str::from_utf8(&header).expect("JSON header");
    let current = format!("\"version\":{}", crate::livecell::forward::wire::LC_VERSION);
    assert!(text.contains(&current));
    Bytes::from(text.replace(&current, "\"version\":1"))
}

/// 不同 `LC_VERSION` 对端的 relay 帧在版本检查时丢弃并计入 rejected，保证订阅页未收推送时 `/metrics` 有观测信号。
#[test]
fn a_relay_tell_from_another_wire_version_is_counted_as_rejected() {
    const REJECTED: &str = "kxed_livecell_relay_total{target=\"topic\",outcome=\"rejected\"}";
    let forward = Arc::new(forward(4));
    let tell = |op| MeshInbound::new(Some(OwnerId::new(2)), other_version(op), Bytes::new());

    forward.clone().on_socket_tell(tell(LcOp::Message)).unwrap();
    assert_eq!(sample(&forward.render_metrics(), REJECTED), Some(0));

    forward.clone().on_socket_tell(tell(LcOp::Relay)).unwrap();
    assert_eq!(sample(&forward.render_metrics(), REJECTED), Some(1));
}

/// WS 代理的握手与逐帧 ask 与 HTTP 转发共用 forward_total，失败告警才覆盖代理路径。
#[test]
fn proxy_replies_and_failures_land_in_forward_total() {
    let forward = forward(4);
    let ok = Ok((
        LcReply::Inline {
            http_status: 200,
            session: None,
        },
        Bytes::new(),
    ));
    forward.record_socket_reply(LcOp::Connect, &ok);
    forward.record_socket_reply(LcOp::Message, &Ok((LcReply::Draining, Bytes::new())));
    let failed = Err(ForwardFailure::Ask(MeshAskError::Timeout));
    forward.record_socket_reply(LcOp::Message, &failed);

    let metrics = forward.render_metrics();
    assert_eq!(count(&metrics, "connect", "ok"), Some(1), "{metrics}");
    assert_eq!(count(&metrics, "message", "draining"), Some(1), "{metrics}");
    assert_eq!(count(&metrics, "message", "timeout"), Some(1), "{metrics}");
}
