//! 持久化存储错误类型及向 `kxed_core::AppErr` 的映射。

use kxed_core::{AppErr, StatusCode};

/// 账本存储层统一错误。
#[derive(Debug, Clone, Eq, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum StoreError {
    #[error("ledger group fence stale: expected >= {expected}, actual {actual}")]
    FenceStale { expected: u64, actual: u64 },
    #[error("ledger store unavailable: {0}")]
    Unavailable(String),
    #[error("ledger store corrupted: {0}")]
    Corrupted(String),
    #[error("ledger store io error: {0}")]
    Io(String),
    #[error("ledger store conflict: {0}")]
    Conflict(String),
}

impl StoreError {
    /// 将存储错误转换为应用层 `AppErr`，区分可重试故障、Fencing 冲突与数据损坏。
    pub fn to_app_err(&self) -> AppErr {
        match self {
            Self::FenceStale { expected, actual } => AppErr::conflict(self.to_string())
                .with_code("ledger_fence_stale")
                .with_detail("expected", expected.to_string())
                .with_detail("actual", actual.to_string()),
            Self::Unavailable(msg) => AppErr::new(StatusCode::SERVICE_UNAVAILABLE, msg.clone())
                .with_code("ledger_store_unavailable"),
            Self::Corrupted(msg) => {
                AppErr::invariant(msg.clone()).with_code("ledger_store_internal")
            }
            Self::Io(msg) => AppErr::internal(msg.clone()).with_code("ledger_store_failed"),
            Self::Conflict(msg) => {
                AppErr::conflict(msg.clone()).with_code("ledger_store_conflict")
            }
        }
    }
}

impl From<StoreError> for AppErr {
    fn from(err: StoreError) -> Self {
        err.to_app_err()
    }
}
