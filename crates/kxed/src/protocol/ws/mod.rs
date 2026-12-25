mod deflate;
mod runtime;
pub(crate) mod socket;
mod writer;

#[cfg(feature = "fuzz")]
pub(crate) use deflate::{derive_accept_key, negotiate_deflate};
pub(crate) use runtime::mount_ws_routes;
pub(crate) const MAX_WEBSOCKET_PAYLOAD: usize = 64 * 1024;
/// tungstenite 每次读 socket 前把读缓冲清零到这个长度；默认 128 KiB 让每个入站帧多一次 128 KiB 的 memset。
/// 超过它的帧按帧长预留容量后分几次读完，上限不变。
pub(crate) const WEBSOCKET_READ_BUFFER: usize = 8 * 1024;

use crate::server::ConnectionReject;
use crate::AppErr;
use axum::extract::ws::Utf8Bytes;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use kxed_core::ConnectionSink;
use kxed_runtime::event::{event_json_result, Event, EventJsonError};
use kxed_runtime::fabric::Reject;

pub(crate) fn is_websocket_upgrade(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get(axum::http::header::UPGRADE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("websocket"))
}

/// 来源超额是 429：只限这一个来源，换个来源或稍后重试即可；全局满与停机仍是 503。
pub(crate) fn websocket_admission_rejection(reject: ConnectionReject) -> Response {
    let (status, message, code) = match reject {
        ConnectionReject::Busy => (
            StatusCode::SERVICE_UNAVAILABLE,
            "WebSocket connection capacity is exhausted",
            "busy",
        ),
        ConnectionReject::SourceBusy => (
            StatusCode::TOO_MANY_REQUESTS,
            "WebSocket connections from this source are exhausted",
            "source_busy",
        ),
        ConnectionReject::Closed => (
            StatusCode::SERVICE_UNAVAILABLE,
            "application is not accepting traffic",
            "closed",
        ),
    };
    AppErr::new(status, message).with_code(code).into_response()
}

/// `Ws` 与 `WsFrame` 由 kxed-core 拥有：只依赖 kernel 的 plugin 也能写出完整的 WebSocket handler，写入面走 `Ws` 自带的 `ConnectionSink`。
pub use kxed_core::{Ws, WsFrame};

/// `Event` 属于 capability crate，进不了 kernel 的 `Ws`：facade 用扩展 trait 补回类型化 Event 发送，编码与超限判定沿用 `ConnCtx::send` 的同一条 WebSocket 路径。
pub trait WsExt {
    fn send<E: Event>(&self, event: E) -> std::result::Result<(), Reject>;
}

impl WsExt for Ws {
    fn send<E: Event>(&self, event: E) -> std::result::Result<(), Reject> {
        send_event(self.sink().as_ref(), &event)
    }
}

/// `WsExt::send` 与 `Conn::send` 共用的编码与入队，只发这一条连接。
pub(crate) fn send_event<E: Event>(
    sink: &dyn ConnectionSink,
    event: &E,
) -> std::result::Result<(), Reject> {
    // 先判 termination：连接已关时不为一次注定丢弃的编码付出代价。
    if sink.is_terminated() {
        return Err(Reject::Closed);
    }
    let json = event_json_result(E::NAME, event).map_err(EventJsonError::reject)?;
    // 这里是唯一一次 UTF-8 校验；帧长上限仍由 sink 的 send_text 判定。
    let text = Utf8Bytes::try_from(json).map_err(|_| Reject::Encode)?;
    sink.send_text(text)
}
