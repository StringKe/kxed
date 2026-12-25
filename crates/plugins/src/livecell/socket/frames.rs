//! WebSocket 帧与 ServerMessage 的互转，以及分片容量对 runtime 限额的启动期约束。

use super::chunks;
use kxed_core::{AppErr, Ws, WsFrame};
use kxed_livecell::{DecodedMessage, LivecellLimits, LivecellRuntime, ServerMessage};
use std::ops::ControlFlow;

/// 只写帧不复查身份：每条出站帧所在回合已先做过一次 authorize 或 activity，再查一次会让每帧的认证存储往返翻倍。
pub(super) async fn send(
    socket: &Ws,
    runtime: &LivecellRuntime,
    response: &ServerMessage,
) -> Result<ControlFlow<()>, AppErr> {
    let bytes = runtime
        .encode_response(response)
        .map_err(crate::livecell::runtime_app_error)?;
    send_bytes(socket, runtime, bytes).await
}

/// `bytes` 已经过 `encode_response` 的限额判定，这里只分片发送。
pub(super) async fn send_bytes(
    socket: &Ws,
    runtime: &LivecellRuntime,
    bytes: Vec<u8>,
) -> Result<ControlFlow<()>, AppErr> {
    let Ok(json) = String::from_utf8(bytes) else {
        return Err(AppErr::invariant("Livecell response frame is not UTF-8"));
    };
    let max_chunks = runtime.config().max_websocket_chunks;
    if json.len() <= chunks::LOCAL_THRESHOLD && max_chunks > 0 {
        return chunks::written(socket.send_text_wait(json).await);
    }
    let frames = chunks::frames(json, max_chunks).map_err(|total| {
        AppErr::new(
            kxed_core::http::StatusCode::PAYLOAD_TOO_LARGE,
            format!("Livecell response requires {total} WebSocket chunks"),
        )
    })?;
    chunks::write_frames(socket, frames).await
}

pub(super) fn frame_slice(frame: &WsFrame) -> &[u8] {
    match frame {
        WsFrame::Text(text) => text.as_bytes(),
        WsFrame::Binary(bytes) => bytes.as_ref(),
    }
}

pub(crate) fn frame_bytes(frame: WsFrame) -> Vec<u8> {
    match frame {
        WsFrame::Text(text) => text.as_bytes().to_vec(),
        WsFrame::Binary(bytes) => bytes.to_vec(),
    }
}

pub(super) fn decode_frame_bytes(
    runtime: &LivecellRuntime,
    bytes: &[u8],
) -> Result<DecodedMessage, AppErr> {
    runtime
        .decode_command(bytes)
        .map_err(|error| AppErr::new(kxed_core::http::StatusCode::BAD_REQUEST, error.to_string()))
}

/// 上传 handler 与 cleanup 各占至多 max_in_flight_uploads 个 plugin task；plugin task group 共 1024 个名额，两者合计不超过一半，命令始终有名额可用。
const MAX_IN_FLIGHT_UPLOADS: usize = 256;

pub(crate) fn validate_limits(config: LivecellLimits) -> kxed_core::plugin::PluginResult {
    if config.max_in_flight_uploads > MAX_IN_FLIGHT_UPLOADS {
        return Err(format!(
            "Livecell max_in_flight_uploads must not exceed {MAX_IN_FLIGHT_UPLOADS}"
        )
        .into());
    }
    let capacity = chunks::capacity(config.max_websocket_chunks);
    if config.max_response_bytes > capacity {
        return Err(format!(
            "Livecell max_response_bytes must not exceed the configured WebSocket chunk capacity {capacity}"
        )
        .into());
    }
    Ok(())
}
