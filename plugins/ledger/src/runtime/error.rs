//! 账本运行时错误类型及向 `kxed_core::AppErr` 的标准映射。

use kxed_core::{AppErr, StatusCode};

use crate::store::StoreError;

/// 账本异步服务统一错误。
#[derive(Debug, Clone, Eq, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum LedgerError {
    #[error("ledger group '{group_id}' is owned by another node")]
    ForeignGroup { group_id: String },
    #[error("ledger placement unavailable for group '{group_id}'")]
    PlacementUnavailable { group_id: String },
    #[error("ledger group '{group_id}' evicted due to stale fence: expected >= {expected}, actual {actual}")]
    FenceStale {
        group_id: String,
        expected: u64,
        actual: u64,
    },
    #[error("ledger commit outcome indeterminate for group '{group_id}': {reason}")]
    Indeterminate { group_id: String, reason: String },
    #[error("ledger service is shutting down")]
    Shutdown,
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl LedgerError {
    /// 将运行时错误映射为 HTTP / RPC 可直接返回的 [`AppErr`]。
    pub fn to_app_err(&self) -> AppErr {
        match self {
            Self::ForeignGroup { group_id } => AppErr::new(
                StatusCode::MISDIRECTED_REQUEST,
                self.to_string(),
            )
            .with_code("ledger_foreign_rejected")
            .with_detail("group_id", group_id.clone()),
            Self::PlacementUnavailable { group_id } => {
                AppErr::new(StatusCode::SERVICE_UNAVAILABLE, self.to_string())
                    .with_code("ledger_placement_unavailable")
                    .with_detail("group_id", group_id.clone())
            }
            Self::FenceStale {
                group_id,
                expected,
                actual,
            } => AppErr::conflict(self.to_string())
                .with_code("ledger_fence_stale")
                .with_detail("group_id", group_id.clone())
                .with_detail("expected", expected.to_string())
                .with_detail("actual", actual.to_string()),
            Self::Indeterminate { group_id, .. } => {
                AppErr::new(StatusCode::SERVICE_UNAVAILABLE, self.to_string())
                    .with_code("ledger_commit_indeterminate")
                    .with_detail("group_id", group_id.clone())
            }
            Self::Shutdown => {
                AppErr::new(StatusCode::SERVICE_UNAVAILABLE, self.to_string())
                    .with_code("ledger_closed")
            }
            Self::Store(err) => err.to_app_err(),
        }
    }
}

impl From<LedgerError> for AppErr {
    fn from(err: LedgerError) -> Self {
        err.to_app_err()
    }
}
