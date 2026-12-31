//! [`ResourceError`] 与 runtime 的 `LiveError`、表格数据源的 `RecordError` 之间的转换。

use super::error::{ResourceError, ResourceErrorKind};
use crate::sdui::table::RecordError;
use crate::sdui::{LiveError, LiveErrorKind};

/// 组件把 Resource 失败直接交给 runtime 时用：`Failed` 的原文只进日志，wire 上是固定文案。
impl From<ResourceError> for LiveError {
    fn from(error: ResourceError) -> Self {
        let live = match error.kind {
            ResourceErrorKind::NotFound => Self::not_found(error.message),
            // Fly 的 Denied 即 runtime 的 Forbidden（HTTP 403），反向转换在下方 `From<LiveError>`。
            ResourceErrorKind::Denied => Self::forbidden(error.message),
            ResourceErrorKind::Invalid => Self::invalid(error.message),
            ResourceErrorKind::Conflict => Self::conflict(error.message),
            ResourceErrorKind::Unconfirmed => Self::unconfirmed(error.message),
            ResourceErrorKind::Failed => return Self::unavailable(error),
        };
        match (error.field, error.field_errors.is_empty()) {
            (_, false) => live.with_fields(error.field_errors),
            (Some(field), true) => live.on_field(field),
            (None, true) => live,
        }
    }
}

/// Resource service 里对返回 `LiveResult` 的组件 API 直接用 `?`；调用 kxed 能力的 `LivecellAppCtx::call` 另有自己的转换。
/// 依赖故障与内部错误的原文不进通知，按 Fly 内置的「操作失败」显示。
impl From<LiveError> for ResourceError {
    fn from(error: LiveError) -> Self {
        let kind = match error.kind() {
            LiveErrorKind::Invalid => ResourceErrorKind::Invalid,
            LiveErrorKind::Forbidden => ResourceErrorKind::Denied,
            LiveErrorKind::NotFound => ResourceErrorKind::NotFound,
            LiveErrorKind::Conflict => ResourceErrorKind::Conflict,
            LiveErrorKind::Unconfirmed => ResourceErrorKind::Unconfirmed,
            _ => return Self::operation(ResourceErrorKind::Failed),
        };
        let mut resource = Self::new(kind, error.message());
        resource.field = error.fields().keys().next().cloned();
        resource.field_errors = error.fields().clone();
        resource
    }
}

/// 列表页的数据源与 Resource 操作共用同一批实现，两个错误类型因此互相可转。
/// 只有 `Failed` 值得重试；`Denied` 转成表格的无权限态，其余转成 permanent。
impl From<ResourceError> for RecordError {
    fn from(error: ResourceError) -> Self {
        let record = match error.kind {
            ResourceErrorKind::Failed => Self::new(error.message),
            ResourceErrorKind::Denied => Self::forbidden(error.message),
            _ => Self::permanent(error.message),
        };
        record.with_localized(error.localized)
    }
}

/// 无权仍是 `Denied`；permanent（非法筛选、失效游标）要用户改了输入才会好，归 `Invalid`。
/// `Conflict` 经 RecordError 往返后因此读作 `Invalid`。
impl From<RecordError> for ResourceError {
    fn from(error: RecordError) -> Self {
        let kind = if error.is_forbidden() {
            ResourceErrorKind::Denied
        } else if error.is_retryable() {
            ResourceErrorKind::Failed
        } else {
            ResourceErrorKind::Invalid
        };
        let mut resource = Self::new(kind, error.message());
        resource.localized = error.into_localized();
        resource
    }
}
