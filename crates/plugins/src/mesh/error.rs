use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode, call_failure_error_of};
use serde::{Deserialize, Serialize};

/// 经 wire 传输的对端业务或协议错误载荷。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RemoteError {
    pub(crate) code: String,
    pub(crate) status: u16,
    pub(crate) message: String,
    pub(crate) not_executed: bool,
}

impl RemoteError {
    pub(crate) fn from_app_err(err: &AppErr) -> Self {
        Self {
            code: err.code().unwrap_or("mesh_remote_failed").to_owned(),
            status: err.status().as_u16(),
            message: err.to_string(),
            not_executed: false,
        }
    }

    pub(crate) fn not_found(method: &str) -> Self {
        Self {
            code: "mesh_method_not_found".to_owned(),
            status: StatusCode::NOT_FOUND.as_u16(),
            message: format!("mesh method or topic not registered: {method}"),
            not_executed: false,
        }
    }

    pub(crate) fn overloaded() -> Self {
        Self {
            code: "mesh_busy".to_owned(),
            status: StatusCode::SERVICE_UNAVAILABLE.as_u16(),
            message: "remote mesh peer reached max_in_flight limit".to_owned(),
            not_executed: true,
        }
    }

    pub(crate) fn reply_too_large(size: usize, limit: usize) -> Self {
        Self {
            code: "mesh_reply_too_large".to_owned(),
            status: StatusCode::PAYLOAD_TOO_LARGE.as_u16(),
            message: format!("mesh reply frame size {size} exceeds max_frame_bytes {limit}"),
            not_executed: false,
        }
    }

    pub(crate) fn decode_failed(detail: impl Into<String>) -> Self {
        Self {
            code: "mesh_decode_failed".to_owned(),
            status: StatusCode::BAD_REQUEST.as_u16(),
            message: detail.into(),
            not_executed: false,
        }
    }

    pub(crate) fn peer_forbidden(peer: &str, method: &str) -> Self {
        Self {
            code: "mesh_peer_forbidden".to_owned(),
            status: StatusCode::FORBIDDEN.as_u16(),
            message: format!("mesh peer `{peer}` is not allowed to invoke `{method}`"),
            not_executed: true,
        }
    }
}

/// 内网双向对等互联操作错误，严格区分 `NotExecuted`、`Indeterminate` 与 `Settled`。
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum MeshError {
    /// 未安装 `MeshPlugin`。
    #[error("mesh plugin is not registered")]
    NotRegistered,
    /// `MeshPlugin` 尚未完成启动或已关闭。
    #[error("mesh plugin is not started")]
    NotStarted,
    /// 目标服务当前无可用在线连接。
    #[error("mesh peer `{peer}` is offline")]
    PeerOffline { peer: String },
    /// 目标服务全部在线实例均处于排水状态，拒绝派发新请求。
    #[error("mesh peer `{peer}` is draining")]
    PeerDraining { peer: String },
    /// 连接在途请求数已达 `max_in_flight` 上限。
    #[error("mesh peer `{peer}` reached max_in_flight limit")]
    Overloaded { peer: String },
    /// 双向握手 PSK 验签或协议版本校验失败。
    #[error("mesh handshake authentication failed: {reason}")]
    AuthFailed { reason: String },
    /// 对端 `app_slug` 不在本地 `allow_peers` 白名单中。
    #[error("mesh peer `{peer}` is not in allow_peers")]
    PeerNotAllowed { peer: String },
    /// 对端通告的 `instance_id` 与当前在线且存活的其他实例冲突。
    #[error("mesh peer `{peer}` instance_id `{instance_id}` conflicts with an active instance")]
    InstanceIdConflict { peer: String, instance_id: String },
    /// 检测到与对端双向互拨，当前出站方向按确定性规则让步。
    #[error(
        "mesh outbound connection to `{peer}` instance `{instance_id}` suppressed due to duplicate direction"
    )]
    DuplicateDirection { peer: String, instance_id: String },
    /// 编码后的帧超出 `max_frame_bytes` 限制。
    #[error("mesh frame size {size} exceeds max_frame_bytes {limit}")]
    FrameTooLarge { size: usize, limit: usize },
    /// 配置错误。
    #[error("mesh configuration invalid: {message}")]
    Config { message: String },
    /// 本地请求载荷编码失败。
    #[error("mesh payload encode failed: {message}")]
    Encode { message: String },
    /// 请求已发出但在截止时间内未收到回复，远端执行结局未知。
    #[error("mesh call `{method}` to `{peer}` timed out")]
    Timeout { peer: String, method: String },
    /// 请求已发出但底层连接断开，远端执行结局未知。
    #[error("mesh connection to `{peer}` lost: {reason}")]
    ConnectionLost { peer: String, reason: String },
    /// 调用被本地或远端取消，结局未知。
    #[error("mesh call `{method}` to `{peer}` was cancelled")]
    Cancelled { peer: String, method: String },
    /// 远端明确返回业务错误。
    #[error("mesh remote error ({code}, status {status}): {message}")]
    Remote {
        code: String,
        status: u16,
        message: String,
    },
    /// 远端未注册对应方法或主题。
    #[error("mesh method or topic `{method}` not found on peer")]
    MethodNotFound { method: String },
    /// 对端返回的载荷解码失败。
    #[error("mesh payload decode failed: {message}")]
    Decode { message: String },
    /// 双向流已关闭。
    #[error("mesh stream closed: {reason}")]
    StreamClosed { reason: String },
    /// 对端违反 Mesh 协议。
    #[error("mesh protocol error: {message}")]
    Protocol { message: String },
}

impl MeshError {
    pub(crate) fn from_remote(peer: &str, method: &str, err: RemoteError) -> Self {
        if err.code == "mesh_method_not_found" {
            return Self::MethodNotFound {
                method: method.to_owned(),
            };
        }
        if err.code == "mesh_timeout" {
            return Self::Timeout {
                peer: peer.to_owned(),
                method: method.to_owned(),
            };
        }
        if err.not_executed && err.code == "mesh_busy" {
            return Self::Overloaded {
                peer: peer.to_owned(),
            };
        }
        if err.not_executed && err.code == "mesh_peer_forbidden" {
            return Self::PeerNotAllowed {
                peer: peer.to_owned(),
            };
        }
        Self::Remote {
            code: err.code,
            status: err.status,
            message: err.message,
        }
    }
}

impl CallFailure for MeshError {
    fn code(&self) -> &'static str {
        match self {
            Self::NotRegistered => "mesh_not_registered",
            Self::NotStarted => "mesh_not_started",
            Self::PeerOffline { .. } => "mesh_peer_unavailable",
            Self::PeerDraining { .. } => "mesh_peer_draining",
            Self::Overloaded { .. } => "mesh_busy",
            Self::AuthFailed { .. } => "mesh_auth_failed",
            Self::PeerNotAllowed { .. } => "mesh_peer_forbidden",
            Self::InstanceIdConflict { .. } => "mesh_instance_id_conflict",
            Self::DuplicateDirection { .. } => "mesh_direction_conflict",
            Self::FrameTooLarge { .. } => "mesh_frame_too_large",
            Self::Config { .. } => "mesh_config_rejected",
            Self::Encode { .. } => "mesh_encode_failed",
            Self::Timeout { .. } => "mesh_timeout",
            Self::ConnectionLost { .. } => "mesh_connection_lost",
            Self::Cancelled { .. } => "mesh_cancelled",
            Self::Remote { .. } => "mesh_remote_failed",
            Self::MethodNotFound { .. } => "mesh_method_not_found",
            Self::Decode { .. } => "mesh_decode_failed",
            Self::StreamClosed { .. } => "mesh_stream_closed",
            Self::Protocol { .. } => "mesh_protocol_failed",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::NotRegistered
            | Self::NotStarted
            | Self::PeerOffline { .. }
            | Self::PeerDraining { .. }
            | Self::Overloaded { .. }
            | Self::AuthFailed { .. }
            | Self::PeerNotAllowed { .. }
            | Self::InstanceIdConflict { .. }
            | Self::DuplicateDirection { .. }
            | Self::FrameTooLarge { .. }
            | Self::Config { .. }
            | Self::Encode { .. } => FailureClass::NotExecuted,
            Self::Timeout { .. } | Self::ConnectionLost { .. } | Self::Cancelled { .. } => {
                FailureClass::Indeterminate
            }
            Self::Remote { .. }
            | Self::MethodNotFound { .. }
            | Self::Decode { .. }
            | Self::StreamClosed { .. }
            | Self::Protocol { .. } => FailureClass::Settled,
        }
    }
}

impl From<MeshError> for AppErr {
    fn from(error: MeshError) -> Self {
        let status = match &error {
            MeshError::NotRegistered => StatusCode::INTERNAL_SERVER_ERROR,
            MeshError::NotStarted
            | MeshError::PeerOffline { .. }
            | MeshError::PeerDraining { .. }
            | MeshError::Overloaded { .. }
            | MeshError::InstanceIdConflict { .. }
            | MeshError::DuplicateDirection { .. } => StatusCode::SERVICE_UNAVAILABLE,
            MeshError::AuthFailed { .. } => StatusCode::UNAUTHORIZED,
            MeshError::PeerNotAllowed { .. } => StatusCode::FORBIDDEN,
            MeshError::FrameTooLarge { .. } => StatusCode::PAYLOAD_TOO_LARGE,
            MeshError::Config { .. } | MeshError::Encode { .. } => StatusCode::BAD_REQUEST,
            MeshError::Timeout { .. } | MeshError::Cancelled { .. } => StatusCode::GATEWAY_TIMEOUT,
            MeshError::MethodNotFound { .. } => StatusCode::NOT_FOUND,
            MeshError::Remote { status, .. } => {
                StatusCode::from_u16(*status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
            }
            MeshError::ConnectionLost { .. }
            | MeshError::Decode { .. }
            | MeshError::StreamClosed { .. }
            | MeshError::Protocol { .. } => StatusCode::BAD_GATEWAY,
        };
        call_failure_error_of(&error, status)
    }
}
