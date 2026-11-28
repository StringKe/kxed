use crate::consensus::types::NodeId;
use kxed_core::{call_failure_error_of, AppErr, CallFailure, FailureClass, StatusCode};

/// 共识插件与引擎操作错误类型。
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ConsensusError {
    /// 当前节点不是 Leader（可选附带已知的 Leader 节点 ID）。
    #[error("consensus node is not the leader")]
    NotLeader { leader_id: Option<NodeId> },
    /// 集群无可用多数派或尚未选出 Leader。
    #[error("consensus cluster has no available quorum or leader")]
    NoQuorum,
    /// 节点正在排空或已关闭，拒绝新请求。
    #[error("consensus node is draining or shut down")]
    Draining,
    /// 提案或线性一致读超时，写操作结局未知。
    #[error("consensus operation timed out; write outcome is indeterminate")]
    Timeout,
    /// 提案在途期间发生 Leader 切换，写操作可能已提交或已丢失。
    #[error("consensus leadership changed while proposal was in flight")]
    LeadershipLost,
    /// 持久化日志或快照存储错误。
    #[error("consensus storage error: {message}")]
    Storage { message: String },
    /// 节点间网络传输错误。
    #[error("consensus transport error: {message}")]
    Transport { message: String },
    /// 序列化或反序列化错误。
    #[error("consensus codec error: {message}")]
    Codec { message: String },
    /// 配置错误。
    #[error("consensus configuration error: {message}")]
    Config { message: String },
    /// Leadership Transfer 失败。
    #[error("consensus leadership transfer failed: {message}")]
    TransferFailed { message: String },
    /// 快照构建、校验或安装失败。
    #[error("consensus snapshot error: {message}")]
    Snapshot { message: String },
    /// 引擎尚未启动或句柄未绑定。
    #[error("consensus engine is not started")]
    NotStarted,
}

impl ConsensusError {
    pub fn storage(message: impl Into<String>) -> Self {
        Self::Storage {
            message: message.into(),
        }
    }

    pub fn transport(message: impl Into<String>) -> Self {
        Self::Transport {
            message: message.into(),
        }
    }

    pub fn codec(message: impl Into<String>) -> Self {
        Self::Codec {
            message: message.into(),
        }
    }

    pub fn config(message: impl Into<String>) -> Self {
        Self::Config {
            message: message.into(),
        }
    }

    pub fn transfer_failed(message: impl Into<String>) -> Self {
        Self::TransferFailed {
            message: message.into(),
        }
    }

    pub fn snapshot(message: impl Into<String>) -> Self {
        Self::Snapshot {
            message: message.into(),
        }
    }
}

impl CallFailure for ConsensusError {
    fn code(&self) -> &'static str {
        match self {
            Self::NotLeader { .. } => "consensus_not_leader",
            Self::NoQuorum => "consensus_no_quorum",
            Self::Draining => "consensus_draining",
            Self::Timeout => "consensus_timeout",
            Self::LeadershipLost => "consensus_leadership_lost",
            Self::Storage { .. } => "consensus_storage_failed",
            Self::Transport { .. } => "consensus_transport_failed",
            Self::Codec { .. } => "consensus_codec_failed",
            Self::Config { .. } => "consensus_config_failed",
            Self::TransferFailed { .. } => "consensus_transfer_failed",
            Self::Snapshot { .. } => "consensus_snapshot_failed",
            Self::NotStarted => "consensus_not_started",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Timeout | Self::LeadershipLost => FailureClass::Indeterminate,
            Self::NotLeader { .. }
            | Self::NoQuorum
            | Self::Draining
            | Self::Transport { .. }
            | Self::TransferFailed { .. }
            | Self::NotStarted => FailureClass::NotExecuted,
            Self::Storage { .. }
            | Self::Codec { .. }
            | Self::Config { .. }
            | Self::Snapshot { .. } => FailureClass::Settled,
        }
    }
}

impl From<ConsensusError> for AppErr {
    fn from(error: ConsensusError) -> Self {
        let status = match error {
            ConsensusError::Timeout | ConsensusError::LeadershipLost => StatusCode::GATEWAY_TIMEOUT,
            ConsensusError::NotLeader { .. }
            | ConsensusError::NoQuorum
            | ConsensusError::Draining
            | ConsensusError::Transport { .. }
            | ConsensusError::TransferFailed { .. }
            | ConsensusError::NotStarted => StatusCode::SERVICE_UNAVAILABLE,
            ConsensusError::Codec { .. } | ConsensusError::Config { .. } => StatusCode::BAD_REQUEST,
            ConsensusError::Storage { .. } | ConsensusError::Snapshot { .. } => {
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        call_failure_error_of(&error, status)
    }
}

#[cfg(test)]
mod tests {
    use super::ConsensusError;
    use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};

    #[test]
    fn error_codes_and_failure_classes_match_naming_contract() {
        let cases = [
            (
                ConsensusError::NotLeader { leader_id: Some(2) },
                "consensus_not_leader",
                FailureClass::NotExecuted,
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            (
                ConsensusError::NoQuorum,
                "consensus_no_quorum",
                FailureClass::NotExecuted,
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            (
                ConsensusError::Draining,
                "consensus_draining",
                FailureClass::NotExecuted,
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            (
                ConsensusError::Timeout,
                "consensus_timeout",
                FailureClass::Indeterminate,
                StatusCode::GATEWAY_TIMEOUT,
            ),
            (
                ConsensusError::LeadershipLost,
                "consensus_leadership_lost",
                FailureClass::Indeterminate,
                StatusCode::GATEWAY_TIMEOUT,
            ),
            (
                ConsensusError::storage("disk io"),
                "consensus_storage_failed",
                FailureClass::Settled,
                StatusCode::INTERNAL_SERVER_ERROR,
            ),
            (
                ConsensusError::transport("reset"),
                "consensus_transport_failed",
                FailureClass::NotExecuted,
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            (
                ConsensusError::codec("bad frame"),
                "consensus_codec_failed",
                FailureClass::Settled,
                StatusCode::BAD_REQUEST,
            ),
            (
                ConsensusError::config("bad peer"),
                "consensus_config_failed",
                FailureClass::Settled,
                StatusCode::BAD_REQUEST,
            ),
            (
                ConsensusError::transfer_failed("target lagging"),
                "consensus_transfer_failed",
                FailureClass::NotExecuted,
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            (
                ConsensusError::snapshot("checksum mismatch"),
                "consensus_snapshot_failed",
                FailureClass::Settled,
                StatusCode::INTERNAL_SERVER_ERROR,
            ),
            (
                ConsensusError::NotStarted,
                "consensus_not_started",
                FailureClass::NotExecuted,
                StatusCode::SERVICE_UNAVAILABLE,
            ),
        ];

        for (error, expected_code, expected_class, expected_status) in cases {
            assert_eq!(error.code(), expected_code);
            assert!(
                !error.code().ends_with("_error"),
                "machine error code must not end with _error: {}",
                error.code()
            );
            assert_eq!(error.class(), expected_class);
            let app_err: AppErr = error.into();
            assert_eq!(app_err.status(), expected_status);
            assert_eq!(app_err.code(), Some(expected_code));
        }
    }
}
