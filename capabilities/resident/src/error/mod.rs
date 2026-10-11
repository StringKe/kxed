//! Resident 面向业务的错误类型。内部的 not-owner、重定向耗尽、候选集为空或
//! degraded 一律对外收敛成 [`ResidentCallError::Unavailable`]；`Superseded`
//! 单独保留：它证明本调用未进入 handler，但只有业务知道重新调用前是否要先重读状态。

mod app_err;

use crate::ResidentIdError;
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
    /// owner 进程未声明该 Resident 类型或没有这个消息名，handler 未执行。
    /// 滚动升级窗口里新旧 binary 并存时出现，旧 owner 换成新版本后重发可能成功。
    #[error("resident type is not registered on the owning process")]
    NotRegistered,
    /// 运行时正在关闭，或进程没有安装 `ResidentPlugin`。
    #[error("resident runtime is closed")]
    Closed,
    /// owner 侧 handler panic。
    #[error("resident handler panicked")]
    Panic,
    /// 传给 `ctx.resident::<R>(id)` 的 id 为空或超长，没有发出调用；id 多半来自请求，转成 400。
    #[error("invalid resident id: {0}")]
    InvalidId(ResidentIdError),
}

/// [`crate::ResidentCtx`] 与本地 service 调用路径上的错误。
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ResidentError {
    /// 运行时正在关闭，或进程没有安装 `ResidentPlugin`。
    #[error("resident runtime is closed")]
    Closed,
    /// 实体 id 为空或超长。
    #[error("invalid resident id: {0}")]
    InvalidId(ResidentIdError),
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

/// 一条 `#[resident]` 声明的位置、名字与键。冲突报错只给 `NAME` 不够：两个
/// module 的同名类型省略 `name` 时 `NAME` 与 `KEY` 都相同，只有类型路径能区分。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeclaredResident {
    /// 声明处的 `module_path!()::TypeName`。
    pub type_path: &'static str,
    pub name: &'static str,
    pub key: u64,
}

impl Display for DeclaredResident {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{} (name {}, key {})",
            self.type_path, self.name, self.key
        )
    }
}

/// `#[resident]` 声明在启动期校验失败的原因。
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ResidentRegistrationError {
    /// 两个名字派生出同一个 64 位键。
    #[error("resident key {key} is derived by both {first} and {second}; write #[resident(name = \"..\")] with a different name on one of them")]
    DuplicateKey {
        key: u64,
        first: DeclaredResident,
        second: DeclaredResident,
    },
    /// 同一 Resident 的两种消息派生出同一个消息键（消息类型同名）。
    #[error("resident {name} handles two messages with the same key: {first} and {second}; write #[handles(name = \"..\")] with a different name on one of them")]
    DuplicateMessage {
        name: &'static str,
        first: &'static str,
        second: &'static str,
    },
    /// 两个声明使用了同一个名字，常见于不同 module 的同名类型。
    #[error("resident name {name} is declared by both {first} and {second}; write #[resident(name = \"..\")] with a different name on one of them")]
    DuplicateName {
        name: &'static str,
        first: DeclaredResident,
        second: DeclaredResident,
    },
    /// 名字为空、含空白字符、非 ASCII 或超长。
    #[error("resident key {key} has invalid name {name:?}; use non-empty ASCII without whitespace, at most 256 bytes")]
    InvalidName { key: u64, name: &'static str },
    /// `MAX_ENCODED_CALL_BYTES` 为零或超过 wire payload 上限。
    #[error("resident {name} declares max_call={declared} bytes; maximum is {limit}, which is also the default when max_call is omitted")]
    CallBytes {
        name: &'static str,
        declared: usize,
        limit: usize,
    },
    /// `MAX_ENCODED_REPLY_BYTES` 为零或超过 wire payload 上限。
    #[error("resident {name} declares max_reply={declared} bytes; maximum is {limit}, which is also the default when max_reply is omitted")]
    ReplyBytes {
        name: &'static str,
        declared: usize,
        limit: usize,
    },
}
