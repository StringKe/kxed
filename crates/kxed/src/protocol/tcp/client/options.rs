use std::fmt;
use std::hash::Hash;
use std::time::Duration;

use tokio::sync::oneshot;
use tokio::task::JoinHandle;

/// 出站 TCP 长连的请求/响应关联器：提取关联 ID 决定按请求配对还是作为服务端推送帧分发。
pub trait TcpFrameCorrelator<Req, Resp>: Send + Sync + 'static {
    type Id: Eq + Hash + Clone + Send + Sync + 'static;

    /// 请求若需要等待响应则返回 `Some(id)`；返回 `None` 表示单向帧。
    fn request_id(&self, request: &Req) -> Option<Self::Id>;

    /// 入站帧若对应某笔在途请求则返回 `Some(id)`；返回 `None` 或无匹配等待者时作为推送帧分发。
    fn response_id(&self, response: &Resp) -> Option<Self::Id>;
}

/// 自动重连指数退避策略。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TcpReconnectPolicy {
    pub initial_delay: Duration,
    pub max_delay: Duration,
    pub jitter_percent: u8,
}

impl Default for TcpReconnectPolicy {
    fn default() -> Self {
        Self {
            initial_delay: Duration::from_secs(1),
            max_delay: Duration::from_secs(30),
            jitter_percent: 25,
        }
    }
}

impl TcpReconnectPolicy {
    #[must_use]
    pub fn with_initial_delay(mut self, delay: Duration) -> Self {
        self.initial_delay = delay.max(Duration::from_millis(1));
        self
    }

    #[must_use]
    pub fn with_max_delay(mut self, delay: Duration) -> Self {
        self.max_delay = delay.max(Duration::from_millis(1));
        self
    }

    #[must_use]
    pub fn with_jitter_percent(mut self, percent: u8) -> Self {
        self.jitter_percent = percent.min(50);
        self
    }

    /// 按连续失败次数计算退避时长；`seed` 由调用方注入便于无副作用单测。
    pub fn delay_for_attempt(&self, attempt: u32, seed: u64) -> Duration {
        let shift = attempt.min(16);
        let factor = 1_u32.checked_shl(shift).unwrap_or(u32::MAX);
        let base = self
            .initial_delay
            .saturating_mul(factor)
            .min(self.max_delay.max(self.initial_delay));
        if self.jitter_percent == 0 {
            return base;
        }
        let span = u64::from(self.jitter_percent) * 2 + 1;
        let offset = (seed % span) as i64 - i64::from(self.jitter_percent);
        let millis = base.as_millis() as i128;
        let adjusted = (millis * (100 + i128::from(offset))) / 100;
        Duration::from_millis(adjusted.max(1) as u64)
    }
}

/// 出站 TCP 长连客户端选项。
#[derive(Clone, Debug)]
pub struct TcpClientOptions {
    pub connect_timeout: Duration,
    pub response_timeout: Duration,
    pub late_response_grace: Duration,
    pub logout_timeout: Duration,
    pub max_in_flight: usize,
    pub write_queue_capacity: usize,
    pub push_queue_capacity: usize,
    pub nodelay: bool,
    pub reconnect_policy: TcpReconnectPolicy,
}

impl Default for TcpClientOptions {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(5),
            response_timeout: Duration::from_secs(10),
            late_response_grace: Duration::from_secs(20),
            logout_timeout: Duration::from_secs(3),
            max_in_flight: 64,
            write_queue_capacity: 256,
            push_queue_capacity: 256,
            nodelay: true,
            reconnect_policy: TcpReconnectPolicy::default(),
        }
    }
}

impl TcpClientOptions {
    #[must_use]
    pub fn with_connect_timeout(mut self, timeout: Duration) -> Self {
        self.connect_timeout = timeout.max(Duration::from_millis(1));
        self
    }

    #[must_use]
    pub fn with_response_timeout(mut self, timeout: Duration) -> Self {
        self.response_timeout = timeout.max(Duration::from_millis(1));
        self
    }

    #[must_use]
    pub fn with_late_response_grace(mut self, grace: Duration) -> Self {
        self.late_response_grace = grace;
        self
    }

    #[must_use]
    pub fn with_logout_timeout(mut self, timeout: Duration) -> Self {
        self.logout_timeout = timeout.max(Duration::from_millis(1));
        self
    }

    #[must_use]
    pub fn with_max_in_flight(mut self, max_in_flight: usize) -> Self {
        self.max_in_flight = max_in_flight.max(1);
        self
    }

    #[must_use]
    pub fn with_write_queue_capacity(mut self, capacity: usize) -> Self {
        self.write_queue_capacity = capacity.max(1);
        self
    }

    #[must_use]
    pub fn with_push_queue_capacity(mut self, capacity: usize) -> Self {
        self.push_queue_capacity = capacity.max(1);
        self
    }

    #[must_use]
    pub fn with_nodelay(mut self, enabled: bool) -> Self {
        self.nodelay = enabled;
        self
    }

    #[must_use]
    pub fn with_reconnect_policy(mut self, policy: TcpReconnectPolicy) -> Self {
        self.reconnect_policy = policy;
        self
    }
}

/// 出站 TCP 长连错误。
#[derive(Debug)]
#[non_exhaustive]
pub enum TcpClientError {
    ConnectTimeout(Duration),
    Io(std::io::Error),
    Codec(String),
    MissingCorrelationId,
    DuplicateCorrelationId,
    Closed,
}

impl fmt::Display for TcpClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ConnectTimeout(timeout) => {
                write!(f, "tcp client connect timed out after {timeout:?}")
            }
            Self::Io(error) => write!(f, "tcp client io error: {error}"),
            Self::Codec(error) => write!(f, "tcp client codec error: {error}"),
            Self::MissingCorrelationId => {
                f.write_str("tcp client request is missing correlation id")
            }
            Self::DuplicateCorrelationId => {
                f.write_str("tcp client duplicate in-flight correlation id")
            }
            Self::Closed => f.write_str("tcp client session closed"),
        }
    }
}

impl std::error::Error for TcpClientError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<std::io::Error> for TcpClientError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

/// 一次带响应请求的提交结果，严格区分「确定未发出」与「写出后结果不明」。
#[derive(Debug)]
pub enum TcpSubmitOutcome<Resp> {
    /// 响应超时前正常收到对端回包。
    Response(Resp),
    /// 写出到网络之前连接已断、编码失败或未获准发出，调用方可以安全重试或换会话重发。
    NotSent,
    /// 请求已进入写出阶段后超时或连接中断；若宽限期内仍可能到达回包则附带 [`TcpLateResponse`]。
    Unknown(Option<TcpLateResponse<Resp>>),
}

/// 响应超时后仍在宽限期内等待的迟到回包句柄。
pub struct TcpLateResponse<Resp> {
    receiver: oneshot::Receiver<Resp>,
    grace: Duration,
    reaper: Option<JoinHandle<()>>,
}

impl<Resp: fmt::Debug> fmt::Debug for TcpLateResponse<Resp> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TcpLateResponse")
            .field("grace", &self.grace)
            .finish()
    }
}

impl<Resp> TcpLateResponse<Resp> {
    pub(crate) fn new(
        receiver: oneshot::Receiver<Resp>,
        grace: Duration,
        reaper: JoinHandle<()>,
    ) -> Self {
        Self {
            receiver,
            grace,
            reaper: Some(reaper),
        }
    }

    /// 等待宽限期内迟到的回包；宽限到期或连接关闭返回 `None`。
    pub async fn wait(mut self) -> Option<Resp> {
        let result =
            tokio::time::timeout(self.grace + Duration::from_millis(50), &mut self.receiver)
                .await
                .ok()
                .and_then(Result::ok);
        if let Some(reaper) = self.reaper.take() {
            reaper.abort();
        }
        result
    }
}
