//! 插件事件总线错误分类及向 [`AppErr`] 的映射。

use crate::{AppErr, StatusCode};

/// 事件发射失败错误分类。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum EventEmitError {
    /// 事件名称为空或仅含空白。
    #[error("event name must not be empty")]
    EmptyName,
    /// 事件载荷序列化失败。
    #[error("failed to encode event payload: {0}")]
    EncodeFailed(String),
    /// 事件级联传播超过最大跳数上限，已拦截防循环放大。
    #[error("event `{event}` exceeded max propagation hops ({hop} > {max_hops})")]
    HopLimitExceeded {
        event: String,
        hop: u8,
        max_hops: u8,
    },
    /// 底层事件总线拒绝了投递（如队列满、载荷过大或正在排空）。
    #[error("event `{event}` was rejected: {reason}")]
    Rejected { event: String, reason: String },
    /// 事件总线或其持久化依赖暂时不可用。
    #[error("event bus unavailable: {0}")]
    Unavailable(String),
}

impl From<EventEmitError> for AppErr {
    fn from(error: EventEmitError) -> Self {
        match &error {
            EventEmitError::EmptyName => {
                AppErr::new(StatusCode::BAD_REQUEST, error.to_string()).with_code("event_invalid")
            }
            EventEmitError::EncodeFailed(_) => {
                AppErr::internal(error).with_code("event_encode_failed")
            }
            EventEmitError::HopLimitExceeded { .. } => {
                AppErr::internal(error).with_code("event_exceeded")
            }
            EventEmitError::Rejected { .. } => {
                AppErr::new(StatusCode::SERVICE_UNAVAILABLE, error.to_string())
                    .with_code("event_rejected")
            }
            EventEmitError::Unavailable(_) => {
                AppErr::new(StatusCode::SERVICE_UNAVAILABLE, error.to_string())
                    .with_code("event_unavailable")
            }
        }
    }
}
