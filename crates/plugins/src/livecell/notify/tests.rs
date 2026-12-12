use super::relay::effect_from_reply;
#[cfg(feature = "livecell-sdui")]
use super::relay::outbound_message;
use super::remote::failure_from_reply;
use super::*;
use crate::livecell::fanout::tests::Recorder;
use crate::livecell::mesh::OwnerId;
#[cfg(feature = "livecell-sdui")]
use kxed_livecell::NotificationRecord;
use kxed_livecell::{LiveError, LiveErrorKind};

const SECRET: &str = "postgres://user:hunter2@db.internal:5432";

fn round_trip(error: LiveError) -> (u16, Bytes, RuntimeError) {
    let (reply, body) = match owner_failure(RuntimeError::Component(error)) {
        Ok(pair) => pair,
        Err(_) => panic!("a component failure must answer with a typed reply"),
    };
    let LcReply::Inline { http_status, .. } = reply else {
        panic!("component failures reply inline: {reply:?}");
    };
    let restored = failure_from_reply(&body, "livecell notify reply");
    (http_status, body, restored)
}

#[test]
fn a_public_component_failure_keeps_kind_message_and_field_across_nodes() {
    let (status, body, restored) = round_trip(
        LiveError::invalid("标题不能为空")
            .on_field("title")
            .with_source(SECRET),
    );
    assert_eq!(status, 422);
    assert!(!String::from_utf8_lossy(&body).contains("hunter2"));
    assert_eq!(
        restored,
        RuntimeError::Component(LiveError::invalid("标题不能为空").on_field("title"))
    );
    let (status, _, restored) = round_trip(LiveError::forbidden("无权查看"));
    assert_eq!(status, 403);
    assert_eq!(
        restored,
        RuntimeError::Component(LiveError::forbidden("无权查看"))
    );
}

#[test]
fn a_private_component_failure_crosses_nodes_without_its_detail() {
    for (error, kind, status) in [
        (LiveError::internal(SECRET), LiveErrorKind::Internal, 500),
        (
            LiveError::unavailable(SECRET),
            LiveErrorKind::Unavailable,
            503,
        ),
    ] {
        let (http_status, body, restored) = round_trip(error);
        assert_eq!(http_status, status);
        assert!(!String::from_utf8_lossy(&body).contains("hunter2"));
        let RuntimeError::Component(restored) = restored else {
            panic!("a component failure restores as a component failure");
        };
        assert_eq!(restored.kind(), kind);
        assert!(!restored.detail().contains("hunter2"));
    }
}

/// 发送节点出站剥离、owner 入站重新封印：owner 的封印密钥与发送节点不同，用零值标签模拟。
#[cfg(feature = "livecell-sdui")]
#[test]
fn a_forwarded_rich_notification_keeps_safe_html_on_the_owner() {
    use kxed_livecell::sdui::{Notification, NotificationTheme};
    use kxed_livecell::PreEscaped;

    let sent = Notification::success("Saved")
        .icon(PreEscaped("<img src=x onerror=alert(1)>"))
        .action_html("<button type=\"button\">Undo</button>")
        .message();
    let mut wire: serde_json::Value =
        serde_json::from_str(&outbound_message(sent)).expect("rich payload is JSON");
    wire["seal"] = serde_json::Value::from("0".repeat(64));
    let record = NotificationRecord {
        id: "n1".to_string(),
        level: "success".to_string(),
        message: peer_message(wire.to_string()),
        read: false,
    };
    let html = NotificationTheme::new().render_to_string(&[record]);
    assert!(html.contains(">Undo</button>"), "{html}");
    assert!(!html.contains("onerror"), "{html}");
}

#[cfg(feature = "livecell-sdui")]
struct Blank;

#[cfg(feature = "livecell-sdui")]
impl kxed_livecell::LiveComponent for Blank {
    async fn event(
        &mut self,
        _event: kxed_livecell::ComponentEvent,
        _ctx: &mut kxed_livecell::EventCtx<'_>,
    ) -> kxed_livecell::LiveResult {
        Ok(())
    }

    fn render(
        &self,
        _ctx: kxed_livecell::RenderCtx<'_>,
        sink: &mut kxed_livecell::RenderSink<'_>,
    ) {
        sink.buf.push_static("blank");
    }
}

/// 页面连上时，已写入会话的通知随握手回执按安装的 renderer 渲染。
#[cfg(feature = "livecell-sdui")]
async fn rendered_notification(plugin: crate::livecell::LivecellPlugin) -> String {
    use kxed_livecell::{ClientKind, ClientMessage, ConnectOutcome, Viewer, PROTOCOL_VERSION};
    let runtime = plugin.page("/blank", || Blank).unwrap().runtime();
    let viewer = Viewer::authenticated("alice").with_guard("user");
    let mounted = runtime.mount("/blank", None, viewer.clone()).await.unwrap();
    assert_eq!(
        runtime
            .notify_viewer(&viewer, ("success", "Saved"))
            .await
            .unwrap(),
        1
    );
    let connect = ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: mounted.guard.clone(),
        csrf: mounted.csrf.clone(),
        revision: mounted.revision,
        event_id: "connect-1".to_string(),
        kind: ClientKind::Connect,
        target: "connect".to_string(),
        payload: serde_json::json!({}),
        updates: Vec::new(),
        calls: Vec::new(),
        last_applied_seq: None,
    };
    let Ok(ConnectOutcome::Attached(connected)) = runtime.connect(connect, &viewer).await else {
        panic!("the page attaches");
    };
    match connected.response.effects.first() {
        Some(Effect::Morph { html, .. }) => html.clone(),
        other => panic!("the connect ack morphs the notification region: {other:?}"),
    }
}

#[cfg(feature = "livecell-sdui")]
#[tokio::test]
async fn the_sdui_notification_renderer_is_installed_unless_the_app_sets_its_own() {
    let html = rendered_notification(crate::livecell::LivecellPlugin::new()).await;
    assert!(html.contains("kxed-notification-region"), "{html}");
    let custom = crate::livecell::LivecellPlugin::new().with_notification_renderer(
        crate::livecell::NotificationRenderer::new(|notifications, sink| {
            sink.buf
                .push_escaped(&format!("custom:{}", notifications[0].message));
        }),
    );
    let html = rendered_notification(custom).await;
    assert!(html.contains("custom:Saved"), "{html}");
    assert!(!html.contains("kxed-notification-region"), "{html}");
}

fn event(bytes: usize) -> Effect {
    Effect::Event {
        name: "livecell:notification".to_string(),
        payload: serde_json::Value::String("n".repeat(bytes)),
    }
}

#[test]
fn a_committed_action_whose_reply_outgrows_one_frame_is_reported_as_outcome_unknown() {
    let (reply, body) = match effect_reply(&event(LC_INLINE_BYTES)) {
        Ok(pair) => pair,
        Err(_) => panic!("an oversized reply must still answer with a typed failure"),
    };
    assert!(
        matches!(
            reply,
            LcReply::Inline {
                http_status: 409,
                ..
            }
        ),
        "{reply:?}"
    );
    assert!(body.len() <= LC_INLINE_BYTES);
    let error = failure_from_reply(&body, "livecell notification action reply");
    assert_eq!(error, RuntimeError::OutcomeUnknown);
}

#[test]
fn a_reply_within_one_frame_still_carries_the_effect() {
    let (reply, body) = match effect_reply(&event(16)) {
        Ok(pair) => pair,
        Err(_) => panic!("a small effect must serialize"),
    };
    assert!(
        matches!(
            reply,
            LcReply::Inline {
                http_status: 200,
                ..
            }
        ),
        "{reply:?}"
    );
    assert!(effect_from_reply(&body).is_ok());
}

fn relay_total(metrics: &LivecellMetrics, outcome: &str) -> usize {
    let prefix = format!("kxed_livecell_relay_total{{target=\"notify\",outcome=\"{outcome}\"}} ");
    metrics
        .render()
        .lines()
        .find_map(|line| line.strip_prefix(prefix.as_str()))
        .and_then(|value| value.parse().ok())
        .unwrap_or(0)
}

fn relayed(refuse: Option<OwnerId>, message: &str) -> (Arc<Recorder>, Arc<LivecellMetrics>) {
    let mesh = Arc::new(Recorder::new(refuse));
    let metrics = Arc::new(LivecellMetrics::new());
    let relay = notify_relay(mesh.clone(), metrics.clone(), [0; 8]);
    relay(
        &Viewer::authenticated("alice").with_guard("user"),
        "info",
        message,
    );
    (mesh, metrics)
}

#[test]
fn a_peer_that_refuses_the_notify_tell_is_counted_rejected_and_the_others_still_get_it() {
    let (mesh, metrics) = relayed(Some(OwnerId::new(3)), "Export ready");
    let peers = mesh.live_owners().len() - 1;
    assert_eq!(relay_total(&metrics, "rejected"), 1);
    assert_eq!(relay_total(&metrics, "sent"), peers - 1);
    let bodies = mesh.bodies();
    assert_eq!(bodies.len(), peers - 1);
    assert!(bodies.iter().all(|body| matches!(
        body,
        LcRelayBody::Notify(notify) if notify.subject == "alice" && notify.message == "Export ready"
    )));
}

/// engine 按编码前的字节数校验 32 KiB；控制字符经 JSON 转义成 6 字节，原文没超限也可能放不进一帧。
#[test]
fn a_notification_that_outgrows_one_frame_once_escaped_is_rejected_for_every_peer() {
    let message = "\u{1}".repeat(LC_INLINE_BYTES / 6 + 1);
    assert!(message.len() < 32 * 1024);
    let (mesh, metrics) = relayed(None, &message);
    let peers = mesh.live_owners().len() - 1;
    assert_eq!(relay_total(&metrics, "rejected"), peers);
    assert_eq!(relay_total(&metrics, "sent"), 0);
    assert!(mesh.bodies().is_empty());
}
