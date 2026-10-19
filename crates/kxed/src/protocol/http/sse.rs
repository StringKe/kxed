//! Server-Sent Events 响应。HTTP transport 进入 drain 时先发一帧带 `retry` 的 `event: kxed.drain`，
//! 再正常结束响应，客户端据此重连到其他实例，停机不必等 drain 切片到期后强制取消连接。

use super::revalidation::{idle_ticks, Credential};
use crate::connection::{create_connection, ConnCtx, ConnectionWire};
use crate::context::operational_runtime;
use crate::events::event_websocket_text;
use crate::outbound::{ClientFrameReceiver, ConnectionFrame};
use crate::{AppCtx, AppErr};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use futures_util::{Stream, StreamExt};
use kxed_core::HttpDrainSignal;
use kxed_fabric::Reject;
use kxed_presence::ClientFrame;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio::time::Interval;

pub use axum::response::sse::{Event, KeepAlive};

/// 没有业务事件时发注释帧的间隔，短于常见代理的空闲断开时间。
pub const DEFAULT_KEEP_ALIVE: Duration = Duration::from_secs(15);
/// drain 时最后一帧的事件名。
pub const DRAIN_EVENT: &str = "kxed.drain";
/// drain 帧建议的重连等待，浏览器 `EventSource` 按它重连。
pub const DRAIN_RETRY: Duration = Duration::from_secs(1);
/// 建立时的身份已登出、被撤销或过期时，流的最后一帧的事件名。
pub const UNAUTHORIZED_EVENT: &str = "kxed.unauthorized";
/// `from_topic` 在进程内缓冲的事件数；客户端读得慢、缓冲满时丢新帧并计数。
pub const TOPIC_QUEUE_CAPACITY: usize = 64;
pub(crate) const DROPPED_METRIC: &str = "kxed_http_sse_drop_total";

type BoxError = Box<dyn std::error::Error + Send + Sync>;
type Drained = Pin<Box<dyn Future<Output = ()> + Send>>;
type Sent = Result<Event, BoxError>;
type Events = Pin<Box<dyn Stream<Item = Sent> + Send>>;

/// `Sse::new(ctx, stream)` 包装业务事件流，`IntoResponse` 后即是 `text/event-stream` 响应。
/// 流一直占着 request permit，准入层因此按来源给它记一条连接名额，同一来源超额时回 429。
/// 请求带身份时，发出事件前与空闲期间按认证记录复查，同一条流至多每秒查一次存储，复查不延长闲置期限。
pub struct Sse<S> {
    stream: S,
    drained: Option<Drained>,
    keep_alive: KeepAlive,
    revalidation: Option<Credential>,
}

impl<S, E> Sse<S>
where
    S: Stream<Item = Result<Event, E>> + Send + 'static,
    E: Into<BoxError>,
{
    pub fn new(ctx: &AppCtx, stream: S) -> Self {
        let drained = ctx.state::<HttpDrainSignal>().map(|signal| {
            let token = signal.0.clone();
            Box::pin(async move { token.cancelled().await }) as Drained
        });
        Self {
            stream,
            drained,
            keep_alive: KeepAlive::new().interval(DEFAULT_KEEP_ALIVE),
            revalidation: Credential::of(ctx),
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
        let events = self.stream.map(|item| item.map_err(Into::<BoxError>::into));
        let events: Events = match self.revalidation {
            Some(credential) => Box::pin(revalidated(credential, events)),
            None => Box::pin(events),
        };
        let stream = Draining {
            inner: Some(events),
            drained: self.drained,
        };
        axum::response::sse::Sse::new(stream)
            .keep_alive(self.keep_alive)
            .into_response()
    }
}

impl Sse<TopicStream> {
    /// 按 `App::channel` 的规则订阅 topic：`broadcast` 到它的 Event 以与 WebSocket 相同的 JSON 作为 `data` 发出。
    /// # Errors
    /// 规则拒绝 403 `channel_denied`、身份失效 401、规则故障 503；runtime 停止服务 503，topic 过长 413，成员数达到上限 429 `topic_limit_exceeded`。
    pub async fn from_topic(ctx: &AppCtx, topic: &str) -> Result<Self, AppErr> {
        kxed_core::authorize_channel(ctx, topic).await?;
        let runtime = operational_runtime(ctx)?;
        let request = ctx.request_context().cloned();
        let (connection, frames) = create_connection(&runtime, ConnectionWire::WebSocket, request);
        // 按 `Identity::uid` 登记后，`disconnect_user` 与撤销全部凭据能立刻结束这条流，不必等下一次事件的身份复查。
        if let Some(identity) = ctx.identity() {
            connection.bind(identity.uid())?;
        }
        connection.join(topic).map_err(|reject| match reject {
            Reject::Busy => AppErr::new(
                StatusCode::TOO_MANY_REQUESTS,
                "topic membership limit reached",
            )
            .with_code("topic_limit_exceeded"),
            other => AppErr::from(other),
        })?;
        let termination = connection.inner.termination.subscribe();
        let (sender, receiver) = mpsc::channel(TOPIC_QUEUE_CAPACITY);
        let pump = tokio::spawn(pump(connection, frames, termination, sender));
        Ok(Self::new(
            ctx,
            TopicStream {
                receiver,
                pump: pump.abort_handle(),
            },
        ))
    }
}

/// `from_topic` 的事件流；丢弃时同时结束进程内的转发任务并退出 topic。
pub struct TopicStream {
    receiver: mpsc::Receiver<Event>,
    pump: tokio::task::AbortHandle,
}

impl Stream for TopicStream {
    type Item = Result<Event, std::convert::Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.receiver.poll_recv(context).map(|event| event.map(Ok))
    }
}

impl Drop for TopicStream {
    fn drop(&mut self) {
        self.pump.abort();
    }
}

/// 连接出站队列由本任务及时读空，背压只落在 SSE 自己的有界缓冲上，广播方不会因慢客户端拿到 `Busy`。
async fn pump(
    connection: ConnCtx,
    mut frames: ClientFrameReceiver,
    mut termination: watch::Receiver<bool>,
    sender: mpsc::Sender<Event>,
) {
    while let Some(queued) = frames.recv_or_terminate(&mut termination).await {
        let (frame, _permits) = queued.into_parts();
        let Some(data) = frame_text(frame) else {
            continue;
        };
        match sender.try_send(Event::default().data(data)) {
            Ok(()) => {}
            Err(mpsc::error::TrySendError::Full(_)) => {
                metrics::counter!(DROPPED_METRIC).increment(1);
            }
            Err(mpsc::error::TrySendError::Closed(_)) => return,
        }
    }
    // 因凭据失效被强制断开时与身份复查一样先发 `kxed.unauthorized`，客户端转去登录而不是重连。
    if connection.inner.termination.close_reason() == Some(kxed_core::CloseReason::Unauthorized) {
        let _ = sender.try_send(unauthorized_farewell());
    }
}

fn unauthorized_farewell() -> Event {
    Event::default()
        .event(UNAUTHORIZED_EVENT)
        .data("unauthorized")
}

fn frame_text(frame: ConnectionFrame) -> Option<String> {
    match frame {
        ConnectionFrame::Shared(frame @ ClientFrame::Event { .. }) => event_websocket_text(&frame)
            .ok()
            .map(|text| text.as_str().to_owned()),
        ConnectionFrame::Shared(ClientFrame::Bytes(bytes)) => {
            String::from_utf8(bytes.to_vec()).ok()
        }
        ConnectionFrame::LocalWebSocketText(text) => Some(text.as_str().to_owned()),
    }
}

/// 计数在第一次丢帧之前就出现在 /metrics，曲线从 0 抬起才可观测。
pub(crate) fn register_metrics() {
    metrics::counter!(DROPPED_METRIC).increment(0);
}

struct Revalidating {
    credential: Credential,
    events: Events,
    idle: Interval,
    ended: bool,
}

/// 发出事件前与空闲期间每个间隔各复查一次：没有事件的流也在登出、撤销或闲置到期后结束，不再占着 topic。
/// 认证失效先发一帧 `kxed.unauthorized` 再结束流，客户端据此转去登录而不是重连；
/// 认证存储连续 `UNAVAILABLE_GRACE_CHECKS` 次复查不可用（503）才结束流，`EventSource` 重连时由 HTTP 准入重新认证。
fn revalidated(
    credential: Credential,
    events: impl Stream<Item = Sent> + Send + 'static,
) -> impl Stream<Item = Sent> + Send {
    let state = Revalidating {
        idle: idle_ticks(Some(&credential)),
        credential,
        events: Box::pin(events),
        ended: false,
    };
    futures_util::stream::unfold(state, |mut state| async move {
        if state.ended {
            return None;
        }
        let failure = loop {
            tokio::select! {
                item = state.events.next() => {
                    let item = item?;
                    match state.credential.check().await {
                        Ok(()) => return Some((item, state)),
                        Err(error) => break error,
                    }
                }
                _ = state.idle.tick() => {
                    if let Err(error) = state.credential.refresh().await {
                        break error;
                    }
                }
            }
        };
        if failure.status() == StatusCode::UNAUTHORIZED {
            state.ended = true;
            return Some((Ok(unauthorized_farewell()), state));
        }
        None
    })
}

struct Draining {
    inner: Option<Events>,
    drained: Option<Drained>,
}

impl Stream for Draining {
    type Item = Sent;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.inner.is_none() {
            return Poll::Ready(None);
        }
        let drained = self
            .drained
            .as_mut()
            .is_some_and(|drained| drained.as_mut().poll(context).is_ready());
        if drained {
            self.inner = None;
            self.drained = None;
            let farewell = Event::default()
                .event(DRAIN_EVENT)
                .retry(DRAIN_RETRY)
                .data("draining");
            return Poll::Ready(Some(Ok(farewell)));
        }
        let polled = self
            .inner
            .as_mut()
            .map_or(Poll::Ready(None), |inner| inner.as_mut().poll_next(context));
        if let Poll::Ready(None) = polled {
            self.inner = None;
        }
        polled
    }
}
