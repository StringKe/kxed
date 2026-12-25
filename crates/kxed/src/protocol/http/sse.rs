//! Server-Sent Events 响应。HTTP transport 进入 drain 时先发一帧带 `retry` 的 `event: kxed.drain`，再正常结束响应，客户端据此重连到其他实例，停机不必等 drain 切片到期后强制取消连接。

use crate::AppCtx;
use futures_util::{Stream, StreamExt};
use kxed_core::http::Response;
use kxed_core::http::response::IntoResponse;
use kxed_core::stream_guard::{Guarded, GuardedStream, StreamEnd};
use std::time::Duration;

pub use kxed_core::http::sse::{Event, KeepAlive};

/// 没有业务事件时发注释帧的间隔，短于常见代理的空闲断开时间。
pub const DEFAULT_KEEP_ALIVE: Duration = Duration::from_secs(15);
/// drain 时最后一帧的事件名。
pub const DRAIN_EVENT: &str = "kxed.drain";
/// drain 帧建议的重连等待，浏览器 `EventSource` 按它重连。
pub const DRAIN_RETRY: Duration = Duration::from_secs(1);
/// 建立时的身份已登出、被撤销或过期时，流的最后一帧的事件名。
pub const UNAUTHORIZED_EVENT: &str = "kxed.unauthorized";

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// `Sse::new(ctx, stream)` 包装业务事件流，`IntoResponse` 后即是 `text/event-stream` 响应。
/// 流一直占着 request permit，准入层因此按来源给它记一条连接名额，同一来源超额时回 429。
/// 请求带身份时，发出事件前与空闲期间按认证记录复查，同一条流至多每秒查一次存储，复查不延长闲置期限。
pub struct Sse<S> {
    stream: S,
    ctx: AppCtx,
    keep_alive: KeepAlive,
}

impl<S, E> Sse<S>
where
    S: Stream<Item = Result<Event, E>> + Send + 'static,
    E: Into<BoxError>,
{
    pub fn new(ctx: &AppCtx, stream: S) -> Self {
        Self {
            stream,
            ctx: ctx.clone(),
            keep_alive: KeepAlive::new().interval(DEFAULT_KEEP_ALIVE),
        }
    }

    pub fn keep_alive(mut self, keep_alive: KeepAlive) -> Self {
        self.keep_alive = keep_alive;
        self
    }
}

impl<S, E> IntoResponse for Sse<S>
where
    S: Stream<Item = Result<Event, E>> + Send + 'static,
    E: Into<BoxError>,
{
    fn into_response(self) -> Response {
        let source = self.stream.map(|item| item.map_err(Into::<BoxError>::into));
        let events = GuardedStream::new(&self.ctx, source).map(|guarded| match guarded {
            Guarded::Item(item) => Some(item),
            Guarded::End(StreamEnd::Drained) => Some(Ok(drain_farewell())),
            Guarded::End(StreamEnd::Unauthorized) => Some(Ok(unauthorized_farewell())),
            Guarded::End(StreamEnd::Unavailable) => None,
        });
        // 认证存储持续不可用时不发终止帧直接结束，`EventSource` 重连时由 HTTP 准入重新认证。
        let stream = events
            .take_while(|event| std::future::ready(event.is_some()))
            .filter_map(std::future::ready);
        kxed_core::http::sse::Sse::new(stream)
            .keep_alive(self.keep_alive)
            .into_response()
    }
}

fn unauthorized_farewell() -> Event {
    Event::default()
        .event(UNAUTHORIZED_EVENT)
        .data("unauthorized")
}

fn drain_farewell() -> Event {
    Event::default()
        .event(DRAIN_EVENT)
        .retry(DRAIN_RETRY)
        .data("draining")
}
