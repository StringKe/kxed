use super::dispatch::{checked_snapshot, fanout_frame};
use crate::server::Runtime;
use bytes::Bytes;
use kxed_runtime::fabric::Reject;
use kxed_runtime::presence::{BroadcastError, ClientFrame};
use std::sync::Arc;

/// 契约事件的发布：name 与 payload 来自 `ctx.publish::<E>`，没有编译期的 `Event::NAME`；可靠订阅的 `seq` 与 `epoch` 随帧送到客户端。
pub(crate) fn broadcast_named(
    runtime: &Arc<Runtime>,
    topic: &str,
    name: &str,
    payload: &serde_json::Value,
    seq: u64,
    epoch: Option<&str>,
) -> std::result::Result<(), BroadcastError> {
    let connections = checked_snapshot(runtime, topic)?;
    fanout_frame(
        runtime,
        topic,
        connections,
        named_frame(name, payload, seq, epoch)?,
        None,
        None,
    )
}

/// 动态事件的帧：WebSocket 侧是现成的 `{kind, body, seq, epoch}` JSON，二进制侧的 body 同值；codec 由事件名派生。
fn named_frame(
    name: &str,
    payload: &serde_json::Value,
    seq: u64,
    epoch: Option<&str>,
) -> std::result::Result<ClientFrame, Reject> {
    let mut frame = serde_json::json!({ "kind": name, "body": payload });
    if seq > 0 {
        frame["seq"] = seq.into();
        if let Some(epoch) = epoch.filter(|epoch| !epoch.is_empty()) {
            frame["epoch"] = epoch.into();
        }
    }
    let websocket = serde_json::to_vec(&frame).map_err(|_| Reject::Encode)?;
    Ok(ClientFrame::event_with_websocket(
        kxed_runtime::event::__event_codec(name),
        Bytes::from(websocket.clone()),
        Bytes::from(websocket),
    ))
}
