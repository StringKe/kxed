use super::super::{ForwardFailure, LcOp, LcReply, LivecellForward};
use crate::mesh::{LocalLivecellMesh, MeshAskError};
use bytes::Bytes;
use kxed_livecell::{Layout, LivecellRuntime};
use std::sync::Arc;
use std::time::Duration;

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
        true,
        max_channels,
        8,
        Duration::from_secs(30),
        false,
    )
}

fn count(metrics: &str, op: &str, outcome: &str) -> Option<u64> {
    let prefix = format!("kxed_livecell_forward_total{{op=\"{op}\",outcome=\"{outcome}\"}} ");
    metrics
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .and_then(|value| value.parse().ok())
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
