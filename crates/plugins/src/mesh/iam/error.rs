use crate::mesh::error::MeshError;
use kxed_core::{call_failure_error_of, AppErr, CallFailure, FailureClass, StatusCode};

/// 跨应用统一身份与 RBAC（`mesh-iam`）操作错误。
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum IamError {
    /// 当前节点未在 `MeshPlugin` 上装配所需的 Hub 或 Spoke 角色。
    #[error("mesh iam {role} is not registered on MeshPlugin")]
    NotRegistered { role: &'static str },
    /// 请求参数非法（如空的 `user_id`、`tenant_id`、`app_slug` 或 `role`）。
    #[error("mesh iam input rejected: {message}")]
    InvalidInput { message: String },
    /// 当前主体无权访问目标应用或缺少所需权限。
    #[error("mesh iam access forbidden: {message}")]
    Forbidden { message: String },
    /// 权限总台或底层传输暂不可用。
    #[error("mesh iam unavailable: {message}")]
    Unavailable { message: String },
    /// 持久化存储或序列化读写失败。
    #[error("mesh iam storage failed: {message}")]
    Storage { message: String },
    /// 底层 Mesh RPC / 通知传输错误。
    #[error("mesh iam transport failed: {0}")]
    Mesh(#[from] MeshError),
}

impl IamError {
    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        Self::InvalidInput {
            message: message.into(),
        }
    }

    #[cfg(any(feature = "mesh-iam-sql", feature = "mesh-iam-redis"))]
    pub(crate) fn storage(message: impl Into<String>) -> Self {
        Self::Storage {
            message: message.into(),
        }
    }
}

impl CallFailure for IamError {
    fn code(&self) -> &'static str {
        match self {
            Self::NotRegistered { .. } => "mesh_iam_not_registered",
            Self::InvalidInput { .. } => "mesh_iam_rejected",
            Self::Forbidden { .. } => "mesh_iam_forbidden",
            Self::Unavailable { .. } => "mesh_iam_unavailable",
            Self::Storage { .. } => "mesh_iam_failed",
            Self::Mesh(err) => match err.class() {
                FailureClass::NotExecuted => "mesh_iam_unavailable",
                FailureClass::Indeterminate | FailureClass::Settled => "mesh_iam_failed",
            },
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Unavailable { .. } => FailureClass::NotExecuted,
            Self::NotRegistered { .. }
            | Self::InvalidInput { .. }
            | Self::Forbidden { .. }
            | Self::Storage { .. } => FailureClass::Settled,
            Self::Mesh(err) => err.class(),
        }
    }
}

impl From<IamError> for AppErr {
    fn from(error: IamError) -> Self {
        let status = match &error {
            IamError::NotRegistered { .. } | IamError::Storage { .. } => {
                StatusCode::INTERNAL_SERVER_ERROR
            }
            IamError::InvalidInput { .. } => StatusCode::BAD_REQUEST,
            IamError::Forbidden { .. } => StatusCode::FORBIDDEN,
            IamError::Unavailable { .. } => StatusCode::SERVICE_UNAVAILABLE,
            IamError::Mesh(err) => match err.class() {
                FailureClass::NotExecuted => StatusCode::SERVICE_UNAVAILABLE,
                FailureClass::Indeterminate => StatusCode::GATEWAY_TIMEOUT,
                FailureClass::Settled => StatusCode::BAD_GATEWAY,
            },
        };
        call_failure_error_of(&error, status)
    }
}
