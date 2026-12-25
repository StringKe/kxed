//! 流式 procedure 的 `text/event-stream` 响应：帧名是 `item`、`error`、`done`，元素与错误的载荷由 [`crate::procedure::Frame`] 编码，与 Tauri `Channel` 同一份定义。

use crate::procedure::{Frame, ProcedureKind, WireItem, WireOutput, encode_frame, frames};
use futures_util::stream::{BoxStream, StreamExt};
use kxed_core::AppErr;
use kxed_core::http::HeaderValue;
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::http::sse::{Event, KeepAlive, Sse};
use std::time::Duration;

/// 没有业务事件时发注释帧的间隔，短于常见代理的空闲断开时间。
const KEEP_ALIVE: Duration = Duration::from_secs(15);

/// `X-Kxed-Kind` 让没有描述文件的页面脚本知道断线后能不能重调：mutation 流重调会重复副作用。
pub(crate) const KIND_HEADER: &str = "x-kxed-kind";

/// 流已由 `Session` 加上复查与 drain 感知：drain、身份失效与认证存储持续不可用都编成一帧 `error` 后结束，没有 `done`。
pub(crate) fn sse(
    stream: BoxStream<'static, Result<WireItem, AppErr>>,
    kind: ProcedureKind,
) -> Response {
    let frames = frames(WireOutput::Stream(stream));
    let mut response = Sse::new(event_stream(frames))
        .keep_alive(KeepAlive::new().interval(KEEP_ALIVE))
        .into_response();
    response
        .headers_mut()
        .insert(KIND_HEADER, HeaderValue::from_static(kind.as_str()));
    response
}

fn event_stream(
    frames: impl futures_util::Stream<Item = Frame> + Send + 'static,
) -> impl futures_util::Stream<Item = Result<Event, std::convert::Infallible>> + Send + 'static {
    frames.map(|frame| {
        let encoded = encode_frame(&frame);
        let data = serde_json::to_string(&encoded).unwrap_or_else(|_| "{}".to_owned());
        let mut event = Event::default().event(frame.kind()).data(data);
        if let Some(cursor) = frame.cursor() {
            event = event.id(cursor);
        }
        Ok(event)
    })
}
