//! 攒批刷盘与入队错误分类：区分可重试、需拆条隔离的毒丸错误与永久错误，并映射稳定 HTTP 错误码。

use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode, call_failure_status};
use kxed_utils::retry::Retryable;
use std::time::Duration;

/// 业务 [`crate::batch_ingest::BatchSink::flush`] 返回的批写错误分类。
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum BatchFlushError {
    /// 暂时性故障（如数据库锁等待、连接抖动、下游 503），应按指数退避重试。
    #[error("retryable batch flush error: {message}")]
    Retryable {
        message: String,
        retry_after: Option<Duration>,
    },
    /// 批次内包含坏记录（如字段越界、唯一键/外键或格式损坏），应二分拆条隔离坏记录并放行好记录。
    #[error("poisoned record in batch: {message}")]
    Poisoned { message: String },
    /// 永久性不可恢复错误（如权限失效、表缺失或下游配置错误），直接送入死信不再重试。
    #[error("fatal batch flush error: {message}")]
    Fatal { message: String },
}

impl BatchFlushError {
    pub fn retryable(message: impl Into<String>) -> Self {
        Self::Retryable {
            message: message.into(),
            retry_after: None,
        }
    }

    pub fn retryable_after(message: impl Into<String>, delay: Duration) -> Self {
        Self::Retryable {
            message: message.into(),
            retry_after: Some(delay),
        }
    }

    pub fn poisoned(message: impl Into<String>) -> Self {
        Self::Poisoned {
            message: message.into(),
        }
    }

    pub fn fatal(message: impl Into<String>) -> Self {
        Self::Fatal {
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Self::Retryable { message, .. }
            | Self::Poisoned { message }
            | Self::Fatal { message } => message,
        }
    }
}

impl Retryable for BatchFlushError {
    fn is_retryable(&self) -> bool {
        matches!(self, Self::Retryable { .. })
    }

    fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::Retryable { retry_after, .. } => *retry_after,
            _ => None,
        }
    }
}

/// 管道查询、入队背压、停机拒收与持久化缓冲操作的统一错误类型。
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum BatchIngestError {
    /// 应用未注册 [`crate::batch_ingest::BatchIngestPlugin`]。
    #[error("BatchIngestPlugin is not registered")]
    NotRegistered,
    #[error("batch ingest pipeline `{pipeline}` is not registered")]
    PipelineNotFound { pipeline: String },
    /// 查询的记录类型 `T` 与管道注册时的类型不一致。
    #[error("batch ingest pipeline `{pipeline}` expects `{expected}`, got `{actual}`")]
    PipelineTypeMismatch {
        pipeline: String,
        expected: &'static str,
        actual: &'static str,
    },
    /// 缓冲队列已达条数或字节上限，按 `BackpressurePolicy::Reject` 拒绝入队。
    #[error(
        "batch ingest pipeline `{pipeline}` is overloaded (items={buffered_items}, bytes={buffered_bytes})"
    )]
    Overloaded {
        pipeline: String,
        buffered_items: usize,
        buffered_bytes: usize,
    },
    /// 管道已进入优雅停机排空阶段，拒绝接收新入队记录。
    #[error("batch ingest pipeline `{pipeline}` is draining")]
    Draining { pipeline: String },
    /// 在 `BackpressurePolicy::Wait` 下等待背压释放时超过请求剩余期限、超时或被取消。
    #[error("batch ingest pipeline `{pipeline}` wait deadline exceeded")]
    DeadlineExceeded { pipeline: String },
    /// 刷批或停机排空超过时限，仍有未完成交付的记录（例如死信接收器持续不可用）。
    #[error(
        "batch ingest pipeline `{pipeline}` deadline exceeded with {undelivered_items} undelivered items"
    )]
    UndeliveredDeadlineExceeded {
        pipeline: String,
        undelivered_items: usize,
    },
    /// 单次提交的数据条数或估算字节数超过缓冲区最大容量上限，永远无法入队。
    #[error(
        "batch ingest payload for `{pipeline}` ({item_bytes} bytes, {item_count} items) exceeds buffer capacity ({max_buffered_bytes} bytes, {max_buffered_items} items)"
    )]
    PayloadTooLarge {
        pipeline: String,
        item_count: usize,
        item_bytes: usize,
        max_buffered_items: usize,
        max_buffered_bytes: usize,
    },
    /// 持久化缓冲后端（如 Redis Stream）暂时不可用（确认未写入或已回滚）。
    #[error("batch ingest backend for `{pipeline}` is unavailable: {message}")]
    BackendUnavailable { pipeline: String, message: String },
    /// 持久化缓冲后端提交或回滚结果不明，无法确认是否已落盘，禁止非幂等自动重放。
    #[error("batch ingest backend outcome for `{pipeline}` is indeterminate: {message}")]
    BackendIndeterminate { pipeline: String, message: String },
    /// 持久化缓冲编解码失败。
    #[error("batch ingest serialization failed for `{pipeline}`: {message}")]
    Serialization { pipeline: String, message: String },
    /// 后台刷批协程已关闭退出。
    #[error("batch ingest pipeline `{pipeline}` is closed")]
    Closed { pipeline: String },
}

impl BatchIngestError {
    fn http_status(&self) -> StatusCode {
        match self {
            Self::Overloaded { .. }
            | Self::Draining { .. }
            | Self::DeadlineExceeded { .. }
            | Self::BackendUnavailable { .. }
            | Self::Closed { .. } => StatusCode::SERVICE_UNAVAILABLE,
            Self::PayloadTooLarge { .. } => StatusCode::PAYLOAD_TOO_LARGE,
            Self::BackendIndeterminate { .. }
            | Self::UndeliveredDeadlineExceeded { .. }
            | Self::NotRegistered
            | Self::PipelineNotFound { .. }
            | Self::PipelineTypeMismatch { .. }
            | Self::Serialization { .. } => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    fn public_message(&self) -> &'static str {
        match self {
            Self::Overloaded { .. } => "batch ingest buffer is overloaded",
            Self::Draining { .. } => "batch ingest pipeline is draining",
            Self::DeadlineExceeded { .. } => "batch ingest wait deadline exceeded",
            Self::UndeliveredDeadlineExceeded { .. } => {
                "batch ingest flush or drain deadline exceeded with undelivered items"
            }
            Self::PayloadTooLarge { .. } => "batch ingest payload exceeds buffer limit",
            Self::BackendUnavailable { .. } => "batch ingest backend is unavailable",
            Self::BackendIndeterminate { .. } => "batch ingest backend outcome is indeterminate",
            Self::Closed { .. } => "batch ingest pipeline is closed",
            Self::NotRegistered
            | Self::PipelineNotFound { .. }
            | Self::PipelineTypeMismatch { .. }
            | Self::Serialization { .. } => "internal error",
        }
    }
}

impl CallFailure for BatchIngestError {
    fn code(&self) -> &'static str {
        match self {
            Self::NotRegistered => "state_not_registered",
            Self::PipelineNotFound { .. } => "batch_ingest_not_found",
            Self::PipelineTypeMismatch { .. } => "batch_ingest_mismatch",
            Self::Overloaded { .. } => "batch_ingest_busy",
            Self::Draining { .. } => "batch_ingest_draining",
            Self::DeadlineExceeded { .. } | Self::UndeliveredDeadlineExceeded { .. } => {
                "batch_ingest_timeout"
            }
            Self::PayloadTooLarge { .. } => "batch_ingest_too_large",
            Self::BackendUnavailable { .. } => "batch_ingest_unavailable",
            Self::BackendIndeterminate { .. } => "batch_ingest_indeterminate",
            Self::Serialization { .. } => "encode_failed",
            Self::Closed { .. } => "batch_ingest_closed",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Overloaded { .. }
            | Self::Draining { .. }
            | Self::DeadlineExceeded { .. }
            | Self::BackendUnavailable { .. }
            | Self::Closed { .. } => FailureClass::NotExecuted,
            Self::BackendIndeterminate { .. } | Self::UndeliveredDeadlineExceeded { .. } => {
                FailureClass::Indeterminate
            }
            Self::NotRegistered
            | Self::PipelineNotFound { .. }
            | Self::PipelineTypeMismatch { .. }
            | Self::PayloadTooLarge { .. }
            | Self::Serialization { .. } => FailureClass::Settled,
        }
    }
}

/// 将 [`BatchIngestError`] 转换为携带稳定状态码与错误码的 [`AppErr`]。
#[track_caller]
pub fn batch_ingest_error_of(error: BatchIngestError) -> AppErr {
    let status = call_failure_status(&error, error.http_status());
    if status.is_server_error() && status != StatusCode::SERVICE_UNAVAILABLE {
        return AppErr::internal(&error)
            .with_code(error.code())
            .with_failure(&error);
    }
    AppErr::new(status, error.public_message())
        .with_code(error.code())
        .with_failure(&error)
}

impl From<BatchIngestError> for AppErr {
    #[track_caller]
    fn from(error: BatchIngestError) -> Self {
        batch_ingest_error_of(error)
    }
}

#[cfg(test)]
mod tests {
    use super::{BatchFlushError, BatchIngestError};
    use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};
    use kxed_utils::retry::Retryable;
    use std::time::Duration;

    #[test]
    fn batch_ingest_errors_map_to_expected_http_codes_and_classes() {
        let overloaded = AppErr::from(BatchIngestError::Overloaded {
            pipeline: "events".to_owned(),
            buffered_items: 100,
            buffered_bytes: 1024,
        });
        assert_eq!(overloaded.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(overloaded.code(), Some("batch_ingest_busy"));
        assert_eq!(CallFailure::class(&overloaded), FailureClass::NotExecuted);

        let draining = AppErr::from(BatchIngestError::Draining {
            pipeline: "events".to_owned(),
        });
        assert_eq!(draining.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(draining.code(), Some("batch_ingest_draining"));
        assert_eq!(CallFailure::class(&draining), FailureClass::NotExecuted);

        let missing = AppErr::from(BatchIngestError::NotRegistered);
        assert_eq!(missing.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(missing.code(), Some("state_not_registered"));

        let indeterminate = AppErr::from(BatchIngestError::BackendIndeterminate {
            pipeline: "events".to_owned(),
            message: "commit failed".to_owned(),
        });
        assert_eq!(indeterminate.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(indeterminate.code(), Some("batch_ingest_indeterminate"));
        assert_eq!(
            CallFailure::class(&indeterminate),
            FailureClass::Indeterminate
        );
        assert!(!CallFailure::class(&indeterminate).can_retry(false));
    }

    #[test]
    fn undelivered_deadline_is_indeterminate_and_not_safe_to_retry() {
        let undelivered = AppErr::from(BatchIngestError::UndeliveredDeadlineExceeded {
            pipeline: "events".to_owned(),
            undelivered_items: 3,
        });
        assert_eq!(undelivered.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(undelivered.code(), Some("batch_ingest_timeout"));
        assert_eq!(
            CallFailure::class(&undelivered),
            FailureClass::Indeterminate
        );
        assert!(!CallFailure::class(&undelivered).can_retry(false));
    }

    #[test]
    fn batch_flush_error_implements_retryable_classification() {
        let retry = BatchFlushError::retryable_after("lock timeout", Duration::from_millis(250));
        assert!(retry.is_retryable());
        assert_eq!(retry.retry_after(), Some(Duration::from_millis(250)));
        assert!(!BatchFlushError::poisoned("bad row").is_retryable());
        assert!(!BatchFlushError::fatal("permission denied").is_retryable());
    }
}
