//! Resource 操作的失败面。五类失败对应五种页面反应：找不到渲染空态，无权渲染拒绝，
//! 冲突提示重试，结果未确认回列表核对，其余按失败提示。错误文案会直接进通知，实现方不要把内部细节写进来。

use kxed_livecell_sdui::table::RecordError;
use std::fmt;

/// 失败的种类。页面据此决定渲染空态还是发通知，产品据此决定要不要重试。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ResourceErrorKind {
    /// 记录不存在，或者当前 viewer 不该知道它存在。
    NotFound,
    /// 当前 viewer 无权执行这个操作。
    Denied,
    /// 并发写冲突、唯一约束冲突这类重试前需要用户介入的失败。
    Conflict,
    /// 写入的结果未确认，例如 COMMIT 回执丢失：记录可能已经生效，重提前要先核对。
    Unconfirmed,
    /// 其余失败，重试可能成功。
    Failed,
}

/// 一次 Resource 操作的失败。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceError {
    kind: ResourceErrorKind,
    message: String,
}

impl ResourceError {
    pub fn new(kind: ResourceErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(ResourceErrorKind::NotFound, message)
    }

    pub fn denied(message: impl Into<String>) -> Self {
        Self::new(ResourceErrorKind::Denied, message)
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

    pub const fn kind(&self) -> ResourceErrorKind {
        self.kind
    }

    pub fn message(&self) -> &str {
        &self.message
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

    /// 通知级别：找不到、无权与结果未确认按 warning 报；其余按 danger 报。
    pub const fn level(&self) -> &'static str {
        match self.kind {
            ResourceErrorKind::NotFound
            | ResourceErrorKind::Denied
            | ResourceErrorKind::Unconfirmed => "warning",
            ResourceErrorKind::Conflict | ResourceErrorKind::Failed => "danger",
        }
    }

    /// 页头在没有记录可展示时的退回文案，与正文失败提示的标题对应；不退回资源名，
    /// 避免和面包屑里同名的列表段相邻重复。
    pub(crate) const fn status_heading(&self) -> &'static str {
        match self.kind {
            ResourceErrorKind::NotFound => "Record not found",
            ResourceErrorKind::Denied => "Access denied",
            ResourceErrorKind::Conflict
            | ResourceErrorKind::Unconfirmed
            | ResourceErrorKind::Failed => "Unable to load",
        }
    }
}

impl fmt::Display for ResourceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ResourceError {}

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

/// 无权仍是 `Denied`；其余永久失败（非法筛选、失效游标）要用户改了输入才会好，归 `Conflict`。
impl From<RecordError> for ResourceError {
    fn from(error: RecordError) -> Self {
        let kind = if error.is_denied() {
            ResourceErrorKind::Denied
        } else if error.is_retryable() {
            ResourceErrorKind::Failed
        } else {
            ResourceErrorKind::Conflict
        };
        Self::new(kind, error.message())
    }
}
