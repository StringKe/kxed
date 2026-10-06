//! Resource 操作的失败面。六类失败对应六种页面反应：找不到渲染空态，无权渲染拒绝，输入非法落到字段上，
//! 冲突提示重试，结果未确认回列表核对，其余按失败提示。错误文案会直接进通知，实现方不要把内部细节写进来。

use kxed_livecell_sdui::table::RecordError;
use kxed_livecell_sdui::LiveError;
use std::fmt;

/// 失败的种类。页面据此决定渲染空态还是发通知，产品据此决定要不要重试。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ResourceErrorKind {
    /// 记录不存在，或者当前 viewer 不该知道它存在。
    NotFound,
    /// 当前 viewer 无权执行这个操作。
    Denied,
    /// 输入不合法：服务端二次校验、类型不符、无效筛选或游标。改了输入才会成功，原样重试没有用。
    Invalid,
    /// 并发写冲突、唯一约束冲突这类重试前需要用户介入的失败。
    Conflict,
    /// 写入的结果未确认，例如 COMMIT 回执丢失：记录可能已经生效，重提前要先核对。
    Unconfirmed,
    /// 其余失败，重试可能成功。
    Failed,
}

/// 一次 Resource 操作的失败。`field` 指向出错的表单字段，页面把文案落到该字段下方。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceError {
    kind: ResourceErrorKind,
    message: String,
    field: Option<String>,
}

impl ResourceError {
    pub fn new(kind: ResourceErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            field: None,
        }
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(ResourceErrorKind::NotFound, message)
    }

    pub fn denied(message: impl Into<String>) -> Self {
        Self::new(ResourceErrorKind::Denied, message)
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(ResourceErrorKind::Invalid, message)
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(ResourceErrorKind::Conflict, message)
    }

    pub fn unconfirmed(message: impl Into<String>) -> Self {
        Self::new(ResourceErrorKind::Unconfirmed, message)
    }

    pub fn failed(message: impl Into<String>) -> Self {
        Self::new(ResourceErrorKind::Failed, message)
    }

    /// 标出出错的表单字段，名字与表单字段名相同，例如 `amount` 或 `lines.0.qty`。
    pub fn on_field(mut self, field: impl Into<String>) -> Self {
        self.field = Some(field.into());
        self
    }

    pub const fn kind(&self) -> ResourceErrorKind {
        self.kind
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn field(&self) -> Option<&str> {
        self.field.as_deref()
    }

    pub const fn is_not_found(&self) -> bool {
        matches!(self.kind, ResourceErrorKind::NotFound)
    }

    pub(crate) const fn is_retryable(&self) -> bool {
        matches!(self.kind, ResourceErrorKind::Failed)
    }

    pub(crate) const fn is_unconfirmed(&self) -> bool {
        matches!(self.kind, ResourceErrorKind::Unconfirmed)
    }

    /// 通知级别：找不到、无权、输入非法与结果未确认按 warning 报；其余按 danger 报。
    pub const fn level(&self) -> &'static str {
        match self.kind {
            ResourceErrorKind::NotFound
            | ResourceErrorKind::Denied
            | ResourceErrorKind::Invalid
            | ResourceErrorKind::Unconfirmed => "warning",
            ResourceErrorKind::Conflict | ResourceErrorKind::Failed => "danger",
        }
    }

    /// 页头在没有记录可展示时退回文案的目录 key，与正文失败提示的标题对应；不退回资源名，
    /// 避免和面包屑里同名的列表段相邻重复。四种页面状态各用一条文案，互不冒充。
    pub(crate) const fn status_heading(&self) -> &'static str {
        match self.kind {
            ResourceErrorKind::NotFound => "fly-record-not-found",
            ResourceErrorKind::Denied => "fly-access-denied",
            ResourceErrorKind::Invalid => "fly-invalid-request",
            ResourceErrorKind::Conflict
            | ResourceErrorKind::Unconfirmed
            | ResourceErrorKind::Failed => "fly-load-failed",
        }
    }
}

impl fmt::Display for ResourceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ResourceError {}

/// 组件把 Resource 失败直接交给 runtime 时用：`Failed` 的原文只进日志，wire 上是固定文案。
impl From<ResourceError> for LiveError {
    fn from(error: ResourceError) -> Self {
        let live = match error.kind {
            ResourceErrorKind::NotFound => Self::not_found(error.message),
            ResourceErrorKind::Denied => Self::forbidden(error.message),
            ResourceErrorKind::Invalid => Self::invalid(error.message),
            ResourceErrorKind::Conflict => Self::conflict(error.message),
            ResourceErrorKind::Unconfirmed => Self::unconfirmed(error.message),
            ResourceErrorKind::Failed => return Self::unavailable(error),
        };
        match error.field {
            Some(field) => live.on_field(field),
            None => live,
        }
    }
}

/// 列表页的数据源与 Resource 操作共用同一批实现，两个错误类型因此互相可转。
/// 只有 `Failed` 值得重试；`Denied` 转成表格的无权限态，其余转成 permanent。
impl From<ResourceError> for RecordError {
    fn from(error: ResourceError) -> Self {
        match error.kind {
            ResourceErrorKind::Failed => Self::new(error.message),
            ResourceErrorKind::Denied => Self::denied(error.message),
            _ => Self::permanent(error.message),
        }
    }
}

/// 无权仍是 `Denied`；permanent（非法筛选、失效游标）要用户改了输入才会好，归 `Invalid`。
/// `Conflict` 经 RecordError 往返后因此读作 `Invalid`。
impl From<RecordError> for ResourceError {
    fn from(error: RecordError) -> Self {
        let kind = if error.is_denied() {
            ResourceErrorKind::Denied
        } else if error.is_retryable() {
            ResourceErrorKind::Failed
        } else {
            ResourceErrorKind::Invalid
        };
        Self::new(kind, error.message())
    }
}
