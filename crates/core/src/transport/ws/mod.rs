mod channel;
#[cfg(test)]
mod channel_tests;
mod control;
mod pump;
#[cfg(test)]
mod tests;

pub use channel::{
    authorize_channel, rule_outcome, ChannelAuthorizer, ChannelCtx, ChannelParams,
    SharedChannelAuthorizer,
};
pub use control::{CloseReason, ConnectionControl, ConnectionId, SharedConnectionControl};

use crate::handler::{AppCtx, AppErr};
use crate::plugin::AppState;
use crate::transport::ConnectionSink;
use crate::{Identity, Reject, RequestContext, Uid};
use axum::extract::ws::{Message, Utf8Bytes, WebSocket};
use axum::http::StatusCode;
use bytes::Bytes;
use futures_util::stream::SplitStream;
use futures_util::{Stream, StreamExt};
use std::future::Future;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

pub use pump::ReadPumpExit;

/// WebSocket handler 的读写句柄。读侧是拆分后的 stream 或 host 驱动的读泵，写侧走 `ConnectionSink`，
/// 因此 kernel 不需要认识 facade 的连接实现。
pub struct Ws {
    inbound: Inbound,
    sink: Arc<dyn ConnectionSink>,
    shutdown: watch::Receiver<bool>,
    app: AppCtx,
    protocol: Option<Arc<str>>,
    connection_id: Option<ConnectionId>,
}

/// 没有 request scope 的 sink 只会出现在 host 自建的测试连接里，空 state 让依赖查找如实返回 `None`。
fn app_of(sink: &dyn ConnectionSink) -> AppCtx {
    sink.request_context().cloned().map_or_else(
        || AppCtx::new(AppState::default()),
        |request| AppCtx::with_request(request).on_connection(),
    )
}

enum Inbound {
    Direct(SplitStream<WebSocket>),
    Pumped(pump::PumpReceiver),
}

impl Ws {
    /// host 为每条已升级的连接构造句柄。`shutdown` 变为 true 与其 sender 被丢弃同样视为关停：
    /// `recv` 返回 `None` 并 terminate sink，所以 host 必须在连接存活期间持有 sender。
    /// 这里由 `recv` 直接读 socket，ping 与 close 只在 handler 位于 `recv` 期间得到应答。
    pub fn new(
        stream: SplitStream<WebSocket>,
        sink: Arc<dyn ConnectionSink>,
        shutdown: watch::Receiver<bool>,
    ) -> Self {
        Self {
            inbound: Inbound::Direct(stream),
            app: app_of(sink.as_ref()),
            sink,
            shutdown,
            protocol: None,
            connection_id: None,
        }
    }

    /// 与 `new` 相同，但读 socket 的是返回的读泵：host 在连接存活期间持续驱动它，
    /// 只推送不读取的 handler 也能应答 ping 与 close，但已预读的数据帧未被 `recv` 取走时读泵停读。
    /// `read_idle_timeout` 内没有任何入站帧（含 Pong）时读泵以 `ReadPumpExit::IdleTimeout` 结束。
    pub fn with_read_pump(
        stream: impl Stream<Item = Result<Message, axum::Error>> + Send + 'static,
        sink: Arc<dyn ConnectionSink>,
        shutdown: watch::Receiver<bool>,
        read_idle_timeout: Option<Duration>,
    ) -> (Self, impl Future<Output = ReadPumpExit> + Send + 'static) {
        let (pump, receiver) = pump::ReadPump::new(stream, read_idle_timeout);
        let ws = Self {
            inbound: Inbound::Pumped(receiver),
            app: app_of(sink.as_ref()),
            sink,
            shutdown,
            protocol: None,
            connection_id: None,
        };
        (ws, pump.run())
    }

    /// host 记下这条连接在本进程 topic 表里的标识，[`Ws::connection_id`] 返回它。
    pub fn with_connection_id(mut self, id: ConnectionId) -> Self {
        self.connection_id = Some(id);
        self
    }

    /// 本进程内的连接标识，传给 `broadcast(..).except(..)` 排除发送者；host 没有登记时为 `None`。
    pub fn connection_id(&self) -> Option<ConnectionId> {
        self.connection_id
    }

    /// host 记下握手时回显给客户端的 `Sec-WebSocket-Protocol`。
    pub fn with_protocol(mut self, protocol: Option<Arc<str>>) -> Self {
        self.protocol = protocol;
        self
    }

    /// 握手协商出的子协议；路由没有声明子协议或客户端没有请求其中任何一个时为 `None`。
    pub fn protocol(&self) -> Option<&str> {
        self.protocol.as_deref()
    }

    /// host 记下握手请求的 [`ClientIp`](crate::ClientIp)，[`Ws::client_ip`] 与连接上的 `AppCtx::client_ip` 都返回它。
    pub fn with_client_ip(mut self, client_ip: Option<IpAddr>) -> Self {
        self.app.client_ip = client_ip;
        self
    }

    /// 握手请求的客户端 IP，与 HTTP handler 的 `ClientIp` 同一结论；host 没有连接信息时为 `None`。
    pub fn client_ip(&self) -> Option<IpAddr> {
        self.app.client_ip()
    }

    pub fn sink(&self) -> &Arc<dyn ConnectionSink> {
        &self.sink
    }

    pub fn request_context(&self) -> Option<&RequestContext> {
        self.sink.request_context()
    }

    pub fn identity(&self) -> Option<Arc<Identity>> {
        self.sink.identity()
    }

    pub fn identity_of(&self, guard: impl AsRef<str>) -> Option<Arc<Identity>> {
        self.sink.identity_of(guard.as_ref())
    }

    /// 升级请求时 primary guard 的认证存储不可用，身份缺席不代表未登录。
    pub fn is_identity_unavailable(&self) -> bool {
        self.app.is_identity_unavailable()
    }

    /// 升级请求时该 guard 的认证存储不可用，身份缺席不代表未登录。
    pub fn is_identity_unavailable_of(&self, guard: impl AsRef<str>) -> bool {
        self.request_context()
            .is_some_and(|context| context.is_identity_unavailable_of(guard))
    }

    /// 消息很密的连接给身份复查定一个间隔，例如 `socket.revalidate_every(Duration::from_secs(1))`：间隔内的
    /// `require_identity`、`grants` 与 `require_*` 不读认证存储，登出与撤销最迟在下一个间隔生效。缺省每次检查都复查。
    pub fn revalidate_every(&self, interval: Duration) {
        self.app.revalidate_every(interval);
    }

    pub async fn recv(&mut self) -> std::result::Result<Option<WsFrame>, AppErr> {
        if self.sink.is_terminated() {
            tokio::task::yield_now().await;
            return Ok(None);
        }
        let received = tokio::select! {
            _ = wait_for_watch(&mut self.shutdown) => Ok(None),
            received = self.inbound.next() => received,
        };
        if !matches!(received, Ok(Some(_))) {
            self.sink.terminate();
        }
        received
    }

    pub fn send_bytes(&self, bytes: Bytes) -> std::result::Result<(), Reject> {
        self.sink.send_bytes(bytes)
    }

    pub fn send_text(&self, text: impl Into<Utf8Bytes>) -> std::result::Result<(), Reject> {
        self.sink.send_text(text.into())
    }

    /// 唯一的等待型发送：等待窗口与连接 termination 由 `ConnectionSink` 实现收口。
    pub async fn send_text_wait(
        &self,
        text: impl Into<Utf8Bytes>,
    ) -> std::result::Result<(), Reject> {
        self.sink.send_text_wait(text.into()).await
    }

    pub fn bind(&self, uid: impl Into<Uid>) -> std::result::Result<(), Reject> {
        self.sink.bind(uid.into())
    }

    pub fn unbind(&self) -> std::result::Result<(), Reject> {
        self.sink.unbind()
    }

    /// 服务端直接把连接加入 topic，不经频道规则；客户端申请的订阅用 [`Ws::subscribe`]。
    pub fn join(&self, topic: &str) -> std::result::Result<(), Reject> {
        self.sink.join(topic)
    }

    /// 加入 topic 并以已 `bind` 的 uid 和 `meta` 登记为成员，同 topic 订阅者收到加入与离开；换绑 uid 后要重新调用。
    /// # Errors
    /// 没有先 `bind` 是 `NoRoute`，`meta` 序列化后超过 512 字节是 `TooLarge`，本进程登记已满 `Busy`，其余同 [`Ws::join`]。
    pub fn join_with(
        &self,
        topic: &str,
        meta: &impl serde::Serialize,
    ) -> std::result::Result<(), Reject> {
        let meta = serde_json::to_vec(meta).map_err(|_| Reject::Encode)?;
        self.sink.join_with(topic, Bytes::from(meta))
    }

    /// 按 `App::channel` 的规则判定后加入 topic，与 `Sse::from_topic` 同一张规则表。
    /// # Errors
    /// 规则拒绝 403 `channel_denied`，身份失效 401，规则故障 503 `channel_unavailable`，topic 数超限 429 `topic_limit_exceeded`。
    pub async fn subscribe(&self, topic: &str) -> std::result::Result<(), AppErr> {
        authorize_channel(&self.app, topic).await?;
        self.sink.join(topic).map_err(|reject| match reject {
            Reject::Busy => AppErr::new(
                StatusCode::TOO_MANY_REQUESTS,
                "this connection has joined too many topics",
            )
            .with_code("topic_limit_exceeded"),
            other => AppErr::from(other),
        })
    }

    pub fn leave(&self, topic: &str) -> std::result::Result<(), Reject> {
        self.sink.leave(topic)
    }

    /// topic 广播写进本连接之前同步调用 `filter(topic, frame)`，`frame` 是带 `topic` 的 JSON 信封：`Some` 写出（可改写），
    /// `None` 丢弃且不计为送达；回调 panic 按丢弃处理并计 `kxed_topic_outbound_filter_panic_total`。
    /// 再次调用替换上一个回调；host 不支持出站过滤时返回 `NoRoute`。
    pub fn filter_outbound<F>(&self, filter: F) -> std::result::Result<(), Reject>
    where
        F: Fn(&str, WsFrame) -> Option<WsFrame> + Send + Sync + 'static,
    {
        self.sink.set_outbound_filter(Arc::new(filter))
    }

    pub fn close(&self) -> std::result::Result<(), Reject> {
        self.sink.close()
    }
}

/// 让 `ws.require_state(..)`、`ws.submit(..)`、`ws.push(..)` 等扩展方法直接作用在连接句柄上。
impl AsRef<AppCtx> for Ws {
    fn as_ref(&self) -> &AppCtx {
        &self.app
    }
}

impl Inbound {
    /// `Ok(None)` 表示对端正常关闭或已离开；两种来源都可安全取消，供 `recv` 与关停信号 select。
    async fn next(&mut self) -> std::result::Result<Option<WsFrame>, AppErr> {
        match self {
            Self::Direct(stream) => loop {
                match classify(stream.next().await) {
                    Received::Frame(frame) => return Ok(Some(frame)),
                    Received::Control => {}
                    Received::Closed => return Ok(None),
                    Received::Failed(error) => return Err(error),
                }
            },
            Self::Pumped(receiver) => receiver.recv().await.unwrap_or(Ok(None)),
        }
    }
}

pub enum WsFrame {
    Text(Utf8Bytes),
    Binary(Bytes),
}

impl WsFrame {
    pub fn json<T: serde::de::DeserializeOwned>(&self) -> std::result::Result<T, AppErr> {
        match self {
            Self::Text(text) => serde_json::from_str(text.as_str()),
            Self::Binary(bytes) => serde_json::from_slice(bytes),
        }
        .map_err(|error| AppErr::new(StatusCode::BAD_REQUEST, error.to_string()))
    }
}

enum Received {
    Frame(WsFrame),
    Control,
    Closed,
    Failed(AppErr),
}

fn classify(message: Option<Result<Message, axum::Error>>) -> Received {
    match message {
        Some(Ok(Message::Text(text))) => Received::Frame(WsFrame::Text(text)),
        Some(Ok(Message::Binary(bytes))) => Received::Frame(WsFrame::Binary(bytes)),
        Some(Ok(Message::Ping(_) | Message::Pong(_))) => Received::Control,
        Some(Ok(Message::Close(_))) | None => Received::Closed,
        Some(Err(error)) if peer_departed(&error) => Received::Closed,
        Some(Err(error)) => {
            Received::Failed(AppErr::new(receive_status(&error), error.to_string()))
        }
    }
}

/// 客户端进程被杀或网络中断时不会发 close 帧；RST、keepalive 或 `TCP_USER_TIMEOUT` 超时与路由不可达
/// 都与正常关闭同属对端离开，不是 handler 错误。
fn peer_departed(error: &axum::Error) -> bool {
    use tungstenite::error::ProtocolError;
    use tungstenite::Error;
    match std::error::Error::source(error).and_then(|source| source.downcast_ref::<Error>()) {
        Some(Error::ConnectionClosed | Error::AlreadyClosed) => true,
        Some(Error::Protocol(ProtocolError::ResetWithoutClosingHandshake)) => true,
        Some(Error::Io(error)) => super::is_peer_departure(error),
        _ => false,
    }
}

/// 入站 message 或 frame 超过升级时设的上限：host 据此以 1009 关闭连接，对端知道是消息过大而不是网络故障。
#[doc(hidden)]
pub fn is_message_too_big(error: &axum::Error) -> bool {
    std::error::Error::source(error)
        .and_then(|source| source.downcast_ref::<tungstenite::Error>())
        .is_some_and(|error| matches!(error, tungstenite::Error::Capacity(_)))
}

/// 超限、协议违规与非法 UTF-8 是对端的错误，与 HTTP 的 4xx 同类；只有本端 I/O 故障才是 500。
fn receive_status(error: &axum::Error) -> StatusCode {
    use tungstenite::Error;
    match std::error::Error::source(error).and_then(|source| source.downcast_ref::<Error>()) {
        Some(Error::Capacity(_) | Error::Protocol(_) | Error::Utf8(_) | Error::AttackAttempt) => {
            StatusCode::BAD_REQUEST
        }
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

/// `wait_for` 先检查当前值，select 之前已经发出的关停不会被错过；返回的 Ref 持有读锁，立即丢弃。
async fn wait_for_watch(shutdown: &mut watch::Receiver<bool>) {
    let _ = shutdown.wait_for(|stopped| *stopped).await;
}
