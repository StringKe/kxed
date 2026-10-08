//! Resident 面向业务的错误类型。内部的 not-owner、重定向耗尽、候选集为空或
//! degraded 一律对外收敛成 [`ResidentCallError::Unavailable`]；`Superseded`
//! 单独保留：它证明本调用未进入 handler，但只有业务知道重新调用前是否要先重读状态。

mod app_err;

use std::fmt::{Display, Formatter};

/// `ResidentRef` 调用路径上的错误。
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ResidentCallError<E> {
    /// 业务 `Resident::handle` 返回的 `Err`。
    #[error("resident handler returned an error: {0}")]
    Business(E),
    /// 业务 `Resident::activate` 返回的 `Err`，`handle` 没有运行；`CallFailure::class` 取业务错误的分类。
    #[error("resident activation returned an error: {0}")]
    Activate(E),
    /// 暂时没有可用的托管进程，或归属正在切换。重试可能成功。
    #[error("no resident host is currently available")]
    Unavailable,
    /// 实例数、mailbox 深度或 id 字节预算已满。
    #[error("resident capacity is exhausted")]
    Busy,
    /// 排队期间本次激活因 `ResidentCtx::supersede` 停用，本调用从未进入 handler。
    /// framework 不自动重试；业务可以重新调用，由新激活从存储重建状态后处理。
    #[error("this resident activation was superseded")]
    Superseded,
    /// 超过调用截止时间仍未得到答复。owner 可能已经执行，结果未知。
    #[error("resident call timed out")]
    Timeout,
    /// 请求已发往 owner，应答到达前连接或进程关闭。owner 可能已经执行，结果
    /// 未知；framework 不重发，是否重试由业务按幂等性决定。
    #[error("resident call was interrupted before a reply arrived")]
    Interrupted,
    /// call 超过 `MAX_ENCODED_CALL_BYTES`，或 `activate` 的错误超过
    /// `MAX_ENCODED_REPLY_BYTES`。handler 未执行。
    #[error("resident call exceeds its byte limit")]
    TooLarge,
    /// call 编解码失败，或 `activate` 的错误编解码失败。handler 未执行。
    #[error("resident call could not be encoded or decoded")]
    Codec,
    /// handler 已执行（或无法证明未执行），但 reply 或业务错误超过上限或编解码失败。
    /// 副作用可能已提交；framework 不重发，是否重试由业务按幂等性决定。
    #[error("resident handler ran but its reply could not be delivered")]
    ReplyUndeliverable,
    /// owner 进程未声明该 Resident 类型、`VERSION` 不匹配或没有这个消息名，handler 未执行。
    /// 滚动升级窗口里新旧 binary 并存时出现，旧 owner 换成新版本后重发可能成功。
    #[error("resident type is not registered on the owning process")]
    NotRegistered,
    /// 运行时正在关闭。
    #[error("resident runtime is closed")]
    Closed,
    /// owner 侧 handler panic。
    #[error("resident handler panicked")]
    Panic,
}

impl<E> ResidentCallError<E> {
    /// 框架结局里确定未进入 handler、原样重发可能成功的集合，与映射为 503 的框架结局一致；`Activate`
    /// 不看业务错误，恒为 false，它的分类用 `CallFailure::class`。framework 自动重试只有 `Unavailable`
    /// 与 `Busy`：`Superseded` 要业务决定是否重读状态，`Closed` 要换实例，`NotRegistered` 要等 owner 升级。
    pub fn is_retryable(&self) -> bool {
        matches!(
            self,
            Self::Unavailable | Self::Busy | Self::Superseded | Self::Closed | Self::NotRegistered
        )
    }

    /// 无法证明 handler 未执行，副作用可能已提交。`Panic` 可能来自 `activate`，
    /// 但调用方无从区分，按已执行处理。与 [`Self::is_retryable`] 不会同时为 true。
    pub fn may_have_executed(&self) -> bool {
        matches!(
            self,
            Self::Business(_)
                | Self::Timeout
                | Self::Interrupted
                | Self::ReplyUndeliverable
                | Self::Panic
        )
    }
}

/// [`crate::ResidentCtx`] 与本地 service 调用路径上的错误。
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ResidentError {
    /// 运行时正在关闭。
    #[error("resident runtime is closed")]
    Closed,
    /// 暂时没有可用的托管进程，或归属正在切换。
    #[error("no resident host is currently available")]
    Unavailable,
    /// 实例数、mailbox 深度或 id 字节预算已满。
    #[error("resident capacity is exhausted")]
    Busy,
    /// Resident 类型未声明。
    #[error("resident type is not registered")]
    NotRegistered,
}

impl ResidentError {
    /// 原样重发可能成功；与映射为 503 的集合一致。
    pub fn is_retryable(&self) -> bool {
        matches!(self, Self::Closed | Self::Unavailable | Self::Busy)
    }
}

/// 一条 `#[resident]` 声明的可定位身份。冲突报错只给 `NAMESPACE` 不够：两个
/// module 的同名类型省略 `namespace` 时 `NAMESPACE` 与 `KEY` 都相同，只有类型路径能区分。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResidentIdentity {
    /// 声明处的 `module_path!()::TypeName`。
    pub type_path: &'static str,
    pub namespace: &'static str,
    pub key: u64,
}

impl Display for ResidentIdentity {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{} (namespace {}, key {})",
            self.type_path, self.namespace, self.key
        )
    }
}

/// `#[resident]` 声明在启动期校验失败的原因。
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ResidentRegistrationError {
    /// 两个 namespace 派生出同一个 64 位键。
    #[error("resident key {key} is derived by both {first} and {second}; give one of them a distinct #[resident] namespace")]
    DuplicateKey {
        key: u64,
        first: ResidentIdentity,
        second: ResidentIdentity,
    },
    /// 同一 Resident 的两种消息派生出同一个消息键（消息类型同名）。
    #[error("resident {namespace} handles two messages with the same key: {first} and {second}; rename one message type")]
    DuplicateMessage {
        namespace: &'static str,
        first: &'static str,
        second: &'static str,
    },
    /// 两个声明使用了同一个 `NAMESPACE`。
    #[error("resident namespace {namespace} is declared by both {first} and {second}; give one of them a distinct #[resident] namespace")]
    DuplicateNamespace {
        namespace: &'static str,
        first: ResidentIdentity,
        second: ResidentIdentity,
    },
    /// `NAMESPACE` 为空、含空白字符、非 ASCII 或超长。
    #[error("resident key {key} has invalid namespace {namespace}")]
    InvalidNamespace { key: u64, namespace: &'static str },
    /// `VERSION` 为零；与 Task、dispatch、Event 一致，版本从 1 起算。
    #[error("resident {namespace} declares version 0; version must start at 1")]
    InvalidVersion { namespace: &'static str },
    /// `MAX_ENCODED_CALL_BYTES` 为零或超过 wire payload 上限。
    #[error("resident {namespace} declares max_call={declared} bytes; maximum is {limit}")]
    CallBytes {
        namespace: &'static str,
        declared: usize,
        limit: usize,
    },
    /// `MAX_ENCODED_REPLY_BYTES` 为零或超过 wire payload 上限。
    #[error("resident {namespace} declares max_reply={declared} bytes; maximum is {limit}")]
    ReplyBytes {
        namespace: &'static str,
        declared: usize,
        limit: usize,
    },
}
