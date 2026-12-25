//! Resident 公开错误类型与声明校验诊断。

mod app_err;

use crate::resident::ResidentIdError;
use std::fmt::{Display, Formatter};

/// [`crate::resident::ResidentRef`] 请求与通知路径返回的错误分类。
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ResidentCallError<E> {
    /// 目标实体的消息处理回调返回了业务错误。
    #[error("resident handler returned an error: {0}")]
    Business(E),
    /// 目标实体在 [`crate::resident::Resident::activate`] 阶段返回业务错误，消息回调未执行。
    #[error("resident activation returned an error: {0}")]
    Activate(E),
    /// 当前无可用托管节点或归属正在收敛切换，确定未执行，可安全重试。
    #[error("no resident host is currently available")]
    Unavailable,
    /// 实例上限、邮箱深度或内存字节预算耗尽，确定未执行，可退避重试。
    #[error("resident capacity is exhausted")]
    Busy,
    /// 排队期间当前激活因 [`crate::resident::ResidentCtx::supersede`] 停用，本调用未进入消息回调。
    #[error("this resident activation was superseded")]
    Superseded,
    /// 等待应答超出调用时限，目标节点可能已执行该调用，执行结局未知。
    #[error("resident call timed out")]
    Timeout,
    /// 请求发出后在收到应答前连接断开或目标停用，执行结局未知，由业务根据幂等性决定是否重试。
    #[error("resident call was interrupted before a reply arrived")]
    Interrupted,
    /// 调用载荷超出 `MAX_ENCODED_CALL_BYTES` 或激活错误超出 `MAX_ENCODED_REPLY_BYTES`，消息回调未执行。
    #[error("resident call exceeds its byte limit")]
    TooLarge,
    /// 调用载荷或激活错误编解码失败，消息回调未执行。
    #[error("resident call could not be encoded or decoded")]
    Codec,
    /// 消息回调已执行但应答或业务错误超限或编解码失败，副作用可能已生效。
    #[error("resident handler ran but its reply could not be delivered")]
    ReplyUndeliverable,
    /// 归属节点未注册该实体类型或消息处理器，消息回调未执行；常见于滚动发布期间版本并存窗口。
    #[error("resident type is not registered on the owning process")]
    NotRegistered,
    /// 本地运行期已关闭、未挂载 [`crate::resident::ResidentPlugin`] 或当前处于运维命令进程。
    #[error("resident runtime is closed")]
    Closed,
    /// 归属节点在激活或消息回调中发生 panic。
    #[error("resident handler panicked")]
    Panic,
    /// 实体标识为空或超出 [`crate::resident::MAX_RESIDENT_ID_BYTES`]，请求未发出。
    #[error("invalid resident id: {0}")]
    InvalidId(ResidentIdError),
}

/// 本地归属查询、视图订阅与服务控制操作返回的错误。
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ResidentError {
    /// 运行期已关闭、未挂载 [`crate::resident::ResidentPlugin`] 或当前处于运维命令进程。
    #[error("resident runtime is closed")]
    Closed,
    /// 实体标识为空或超出长度上限。
    #[error("invalid resident id: {0}")]
    InvalidId(ResidentIdError),
    /// 放置视图未就绪、处于降级态或当前无可用托管节点。
    #[error("no resident host is currently available")]
    Unavailable,
    /// 本地实例数、邮箱深度或字节预算耗尽。
    #[error("resident capacity is exhausted")]
    Busy,
    /// 目标实体类型未在当前进程注册。
    #[error("resident type is not registered")]
    NotRegistered,
}

/// 单条 `#[resident]` 声明的源码路径、逻辑名称与派生键，用于在启动期诊断重名或键冲突。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeclaredResident {
    /// 声明位置的 `module_path!()::TypeName`。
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

/// 启动期校验 `#[resident]` 与 `#[handles]` 声明失败的原因。
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ResidentRegistrationError {
    /// 两个不同的实体名称派生出了相同的 64 位路由键。
    #[error(
        "resident key {key} is derived by both {first} and {second}; write #[resident(name = \"..\")] with a different name on one of them"
    )]
    DuplicateKey {
        key: u64,
        first: DeclaredResident,
        second: DeclaredResident,
    },
    /// 同一实体上的两条消息声明派生出了相同的消息键。
    #[error(
        "resident {name} handles two messages with the same key: {first} and {second}; write #[handles(name = \"..\")] with a different name on one of them"
    )]
    DuplicateMessage {
        name: &'static str,
        first: &'static str,
        second: &'static str,
    },
    /// 两处实体声明使用了相同的逻辑名称。
    #[error(
        "resident name {name} is declared by both {first} and {second}; write #[resident(name = \"..\")] with a different name on one of them"
    )]
    DuplicateName {
        name: &'static str,
        first: DeclaredResident,
        second: DeclaredResident,
    },
    /// 实体名称为空、包含空白或非 ASCII 字符，或超出 256 字节。
    #[error(
        "resident key {key} has invalid name {name:?}; use non-empty ASCII without whitespace, at most 256 bytes"
    )]
    InvalidName { key: u64, name: &'static str },
    /// `max_call` 为零或超出传输层单帧上限。
    #[error(
        "resident {name} declares max_call={declared} bytes; maximum is {limit}, which is also the default when max_call is omitted"
    )]
    CallBytes {
        name: &'static str,
        declared: usize,
        limit: usize,
    },
    /// `max_reply` 为零或超出传输层单帧上限。
    #[error(
        "resident {name} declares max_reply={declared} bytes; maximum is {limit}, which is also the default when max_reply is omitted"
    )]
    ReplyBytes {
        name: &'static str,
        declared: usize,
        limit: usize,
    },
}
