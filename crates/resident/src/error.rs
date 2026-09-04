//! Resident 面向业务的错误类型。内部的 not-owner、重定向耗尽、候选集为空或
//! degraded 一律对外收敛成 [`ResidentCallError::Unavailable`]；`Superseded`
//! 单独保留，因为它意味着「不要重试，你的状态已被别人接管」。

use std::fmt::{Debug, Display, Formatter};

/// `ResidentRef` 调用路径上的错误；`ResidentRef` 在后续 slice 落地。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResidentCallError<E> {
    /// 业务 `Resident::handle` 返回的 `Err`。
    Business(E),
    /// 业务 `Resident::activate` 返回的 `Err`。
    Activate(E),
    /// 暂时没有可用的托管进程，或归属正在切换。重试可能成功。
    Unavailable,
    /// 实例数、mailbox 深度或 id 字节预算已满。
    Busy,
    /// 处理期间本次激活被停用或被抢占，本调用未完成。
    Superseded,
    /// 超过调用截止时间仍未得到答复。owner 可能已经执行，结果未知。
    Timeout,
    /// 请求已发往 owner，应答到达前连接或进程关闭。owner 可能已经执行，结果
    /// 未知；framework 不重发，是否重试由业务按幂等性决定。
    Interrupted,
    /// 编码超过 `MAX_ENCODED_CALL_BYTES` / `MAX_ENCODED_REPLY_BYTES`。
    TooLarge,
    /// 编解码失败。
    Codec,
    /// owner 进程未声明该 Resident 类型，或 `VERSION` 不匹配。
    NotRegistered,
    /// 运行时正在关闭。
    Closed,
    /// owner 侧 handler panic。
    Panic,
}

impl<E: Display> Display for ResidentCallError<E> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Business(error) => {
                write!(formatter, "resident handler returned an error: {error}")
            }
            Self::Activate(error) => {
                write!(formatter, "resident activation returned an error: {error}")
            }
            Self::Unavailable => formatter.write_str("no resident host is currently available"),
            Self::Busy => formatter.write_str("resident capacity is exhausted"),
            Self::Superseded => formatter.write_str("this resident activation was superseded"),
            Self::Timeout => formatter.write_str("resident call timed out"),
            Self::Interrupted => {
                formatter.write_str("resident call was interrupted before a reply arrived")
            }
            Self::TooLarge => formatter.write_str("resident call or reply exceeds its byte limit"),
            Self::Codec => {
                formatter.write_str("resident call or reply could not be encoded or decoded")
            }
            Self::NotRegistered => {
                formatter.write_str("resident type is not registered on the owning process")
            }
            Self::Closed => formatter.write_str("resident runtime is closed"),
            Self::Panic => formatter.write_str("resident handler panicked"),
        }
    }
}

impl<E: Debug + Display> std::error::Error for ResidentCallError<E> {}

/// [`crate::ResidentCtx`] 与本地 service 调用路径上的错误。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResidentError {
    /// 运行时正在关闭。
    Closed,
    /// 暂时没有可用的托管进程，或归属正在切换。
    Unavailable,
    /// 实例数、mailbox 深度或 id 字节预算已满。
    Busy,
    /// Resident 类型未声明。
    NotRegistered,
    /// `ResidentCtx::state::<T>()` 请求的类型未通过 `PluginStart::provide` 安装。
    StateMissing(&'static str),
}

impl Display for ResidentError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Closed => formatter.write_str("resident runtime is closed"),
            Self::Unavailable => formatter.write_str("no resident host is currently available"),
            Self::Busy => formatter.write_str("resident capacity is exhausted"),
            Self::NotRegistered => formatter.write_str("resident type is not registered"),
            Self::StateMissing(type_name) => {
                write!(formatter, "resident state {type_name} was not provided")
            }
        }
    }
}

impl std::error::Error for ResidentError {}

/// 一条 `#[resident]` 声明的可定位身份。冲突报错只给 `NAMESPACE` 是不够的：
/// 两个不同 module 的同名类型省略 `namespace` 时，两条声明的 `NAMESPACE` 与
/// `KIND` 完全相同，只有类型路径能指向具体是哪两处代码。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResidentIdentity {
    /// 声明处的 `module_path!()::TypeName`。
    pub type_path: &'static str,
    pub namespace: &'static str,
    pub kind: u16,
}

impl Display for ResidentIdentity {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{} (namespace {}, kind {})",
            self.type_path, self.namespace, self.kind
        )
    }
}

/// `#[resident]` 声明在启动期校验失败的原因。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResidentRegistrationError {
    /// 两个声明使用了同一个 wire `KIND`。
    DuplicateKind {
        kind: u16,
        first: ResidentIdentity,
        second: ResidentIdentity,
    },
    /// 两个声明使用了同一个 `NAMESPACE`。
    DuplicateNamespace {
        namespace: &'static str,
        first: ResidentIdentity,
        second: ResidentIdentity,
    },
    /// `KIND` 落在 `kxed_fabric::KIND_RESERVED` 及以下的保留段。
    ReservedKind { kind: u16, namespace: &'static str },
    /// `NAMESPACE` 为空、含空白字符、非 ASCII 或超长。
    InvalidNamespace { kind: u16, namespace: &'static str },
    /// `MAX_ENCODED_CALL_BYTES` 为零或超过 wire payload 上限。
    CallBytes {
        namespace: &'static str,
        declared: usize,
        limit: usize,
    },
    /// `MAX_ENCODED_REPLY_BYTES` 为零或超过 wire payload 上限。
    ReplyBytes {
        namespace: &'static str,
        declared: usize,
        limit: usize,
    },
}

impl Display for ResidentRegistrationError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DuplicateKind { kind, first, second } => write!(
                formatter,
                "resident kind {kind} is declared by both {first} and {second}; give one of them a distinct #[resident] namespace or kind"
            ),
            Self::DuplicateNamespace { namespace, first, second } => write!(
                formatter,
                "resident namespace {namespace} is declared by both {first} and {second}; give one of them a distinct #[resident] namespace"
            ),
            Self::ReservedKind { kind, namespace } => write!(
                formatter,
                "resident kind {kind} for {namespace} is reserved; specify a distinct non-reserved #[resident] kind"
            ),
            Self::InvalidNamespace { kind, namespace } => {
                write!(formatter, "resident kind {kind} has invalid namespace {namespace}")
            }
            Self::CallBytes { namespace, declared, limit } => write!(
                formatter,
                "resident {namespace} declares max_call={declared} bytes; maximum is {limit}"
            ),
            Self::ReplyBytes { namespace, declared, limit } => write!(
                formatter,
                "resident {namespace} declares max_reply={declared} bytes; maximum is {limit}"
            ),
        }
    }
}

impl std::error::Error for ResidentRegistrationError {}
