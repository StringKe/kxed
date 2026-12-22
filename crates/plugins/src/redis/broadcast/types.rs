//! 跨进程广播事件、订阅选项与错误类型。

use crate::redis::RedisError;
use kxed_core::plugin::PluginStopToken;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

/// 订阅方本地接收缓冲区的默认容量。
pub const DEFAULT_BROADCAST_CAPACITY: usize = 256;

const DEFAULT_RECONNECT_INITIAL: Duration = Duration::from_millis(200);
const DEFAULT_RECONNECT_MAX: Duration = Duration::from_secs(15);
const DEFAULT_SUBSCRIBE_TIMEOUT: Duration = Duration::from_secs(5);
const MIN_BACKOFF: Duration = Duration::from_millis(5);
const MIN_SUBSCRIBE_TIMEOUT: Duration = Duration::from_millis(50);

/// 广播订阅端收到的事件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BroadcastEvent<T> {
    /// 收到一条广播消息。
    Message(T),
    /// 本地缓冲溢出丢弃的消息条数；调用方可据此触发缓存刷新或游标补拉。
    Lagged(u64),
    /// Redis Pub/Sub 断线重连并重新订阅成功；缓存失效订阅方应立即清空本地缓存覆盖断线窗口。
    Reconnected,
}

/// 广播订阅配置项：控制本进程回环过滤、本地缓冲容量、重连退避与优雅取消信号。
#[derive(Clone)]
pub struct BroadcastSubscribeOptions {
    /// 为 `true` 时忽略同一个 [`BroadcastBus`](super::BroadcastBus) 实例发出的回环消息。
    pub skip_self: bool,
    /// 本地接收缓冲区容量（至少为 1）。
    pub capacity: usize,
    pub(super) stop: Option<PluginStopToken>,
    pub(super) cancel: Option<watch::Receiver<bool>>,
    pub(super) reconnect_initial_backoff: Duration,
    pub(super) reconnect_max_backoff: Duration,
    pub(super) subscribe_timeout: Duration,
}

impl fmt::Debug for BroadcastSubscribeOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BroadcastSubscribeOptions")
            .field("skip_self", &self.skip_self)
            .field("capacity", &self.capacity)
            .field("has_stop_token", &self.stop.is_some())
            .field("has_cancel_watch", &self.cancel.is_some())
            .field("reconnect_initial_backoff", &self.reconnect_initial_backoff)
            .field("reconnect_max_backoff", &self.reconnect_max_backoff)
            .field("subscribe_timeout", &self.subscribe_timeout)
            .finish()
    }
}

impl Default for BroadcastSubscribeOptions {
    fn default() -> Self {
        Self {
            skip_self: false,
            capacity: DEFAULT_BROADCAST_CAPACITY,
            stop: None,
            cancel: None,
            reconnect_initial_backoff: DEFAULT_RECONNECT_INITIAL,
            reconnect_max_backoff: DEFAULT_RECONNECT_MAX,
            subscribe_timeout: DEFAULT_SUBSCRIBE_TIMEOUT,
        }
    }
}

impl BroadcastSubscribeOptions {
    /// 构造默认订阅选项（不忽略自身、容量 256）。
    pub fn new() -> Self {
        Self::default()
    }

    /// 设置是否忽略本进程（同一 [`BroadcastBus`](super::BroadcastBus) 实例）发出的自回环消息。
    #[must_use]
    pub fn with_skip_self(mut self, skip_self: bool) -> Self {
        self.skip_self = skip_self;
        self
    }

    /// 设置本地接收缓冲区容量（小于 1 时自动钳位到 1）。
    #[must_use]
    pub fn with_capacity(mut self, capacity: usize) -> Self {
        self.capacity = capacity.max(1);
        self
    }

    /// 绑定插件停机令牌；收到停机信号时立即退出订阅循环并释放连接。
    #[must_use]
    pub fn with_stop_token(mut self, stop: PluginStopToken) -> Self {
        self.stop = Some(stop);
        self
    }

    /// 绑定自定义布尔取消信号（值为 `true` 或发送端关闭时优雅退出）。
    #[must_use]
    pub fn with_cancel_watch(mut self, cancel: watch::Receiver<bool>) -> Self {
        self.cancel = Some(cancel);
        self
    }

    /// 调整断线重连的指数退避初始与最大间隔。
    #[must_use]
    pub fn with_reconnect_backoff(mut self, initial: Duration, max: Duration) -> Self {
        let initial = initial.max(MIN_BACKOFF);
        self.reconnect_initial_backoff = initial;
        self.reconnect_max_backoff = max.max(initial);
        self
    }

    /// 调整单次建连与 `SUBSCRIBE`/`SSUBSCRIBE` 超时上限。
    #[must_use]
    pub fn with_subscribe_timeout(mut self, timeout: Duration) -> Self {
        self.subscribe_timeout = timeout.max(MIN_SUBSCRIBE_TIMEOUT);
        self
    }
}

/// 广播发布或消息解码失败错误。
#[derive(Debug)]
#[non_exhaustive]
pub enum BroadcastError {
    /// 主题名无效（为空或仅含空白）。
    InvalidTopic(String),
    /// 载荷 JSON 序列化失败。
    Encode(serde_json::Error),
    /// 载荷 JSON 反序列化失败。
    Decode(serde_json::Error),
    /// Redis Pub/Sub 命令执行失败。
    Redis(RedisError),
    /// Redis Pub/Sub 发布超过预算超时。
    Timeout,
}

impl fmt::Display for BroadcastError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidTopic(reason) => write!(f, "invalid broadcast topic: {reason}"),
            Self::Encode(error) => write!(f, "broadcast payload encode failed: {error}"),
            Self::Decode(error) => write!(f, "broadcast payload decode failed: {error}"),
            Self::Redis(error) => write!(f, "broadcast redis publish failed: {error}"),
            Self::Timeout => f.write_str("broadcast redis publish timed out"),
        }
    }
}

impl std::error::Error for BroadcastError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Encode(error) | Self::Decode(error) => Some(error),
            Self::Redis(error) => Some(error),
            Self::InvalidTopic(_) | Self::Timeout => None,
        }
    }
}

impl From<RedisError> for BroadcastError {
    fn from(error: RedisError) -> Self {
        Self::Redis(error)
    }
}

kxed_core::impl_call_failure!(BroadcastError {
    BroadcastError::InvalidTopic(_) => ("broadcast_invalid_topic", Settled, BAD_REQUEST),
    BroadcastError::Encode(_) => ("broadcast_encode_failed", Settled, INTERNAL_SERVER_ERROR),
    BroadcastError::Decode(_) => ("broadcast_decode_failed", Settled, INTERNAL_SERVER_ERROR),
    BroadcastError::Redis(_) => ("broadcast_redis_failed", Indeterminate, SERVICE_UNAVAILABLE),
    BroadcastError::Timeout => ("broadcast_timeout", Indeterminate, GATEWAY_TIMEOUT),
});

#[derive(Clone, Debug)]
pub(super) enum RawBroadcastItem {
    Message(Arc<[u8]>),
    Lagged(u64),
    Reconnected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ReadyState {
    Pending,
    Ready,
    Closed,
}
