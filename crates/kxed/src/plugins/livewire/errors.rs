//! Livewire 运行期错误到 HTTP 响应 / AppErr 的映射；从 `livewire.rs` 拆出以控制单文件行数。
use super::http;
use crate::AppErr;
use axum::extract::Json;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use kxed_livewire::{MountError, RuntimeError};

pub(super) fn runtime_error_response(error: RuntimeError) -> axum::response::Response {
    let status = runtime_status(&error);
    (
        status,
        Json(serde_json::json!({ "error": error.to_string() })),
    )
        .into_response()
}

pub(super) fn mount_error_response(error: MountError) -> axum::response::Response {
    let status = mount_status(&error);
    http::json_bytes(
        status,
        serde_json::to_vec(&serde_json::json!({ "error": error.to_string() }))
            .expect("Livewire mount error JSON"),
    )
}

pub(super) fn mount_status(error: &MountError) -> StatusCode {
    match error {
        MountError::NotFound => StatusCode::NOT_FOUND,
        MountError::Capacity | MountError::Draining => StatusCode::SERVICE_UNAVAILABLE,
        MountError::ResourceLimit { .. } => StatusCode::PAYLOAD_TOO_LARGE,
        MountError::Component(_) => StatusCode::UNPROCESSABLE_ENTITY,
        MountError::PrivateTopicUnauthorized | MountError::SessionUnauthorized => {
            StatusCode::FORBIDDEN
        }
        MountError::InvalidPath
        | MountError::DuplicatePath(_)
        | MountError::AmbiguousPath { .. }
        | MountError::TooManyTopics
        | MountError::Entropy
        | MountError::TokenCollision
        | MountError::SessionUnavailable => StatusCode::INTERNAL_SERVER_ERROR,
        // 归址不可用时宁可不创建 page：给可重试的 503 而不是 500。
        MountError::Addressing => StatusCode::SERVICE_UNAVAILABLE,
    }
}

pub(super) fn runtime_app_error(error: RuntimeError) -> AppErr {
    AppErr::new(runtime_status(&error), error.to_string())
}

pub(super) fn runtime_status(error: &RuntimeError) -> StatusCode {
    match error {
        RuntimeError::PageNotFound => StatusCode::NOT_FOUND,
        RuntimeError::Unauthorized => StatusCode::FORBIDDEN,
        RuntimeError::NotificationNotFound => StatusCode::NOT_FOUND,
        RuntimeError::Revision { .. } | RuntimeError::EventIdConflict => StatusCode::CONFLICT,
        // handler 已写完字节后 page 才被替换：可重试会重复上传副作用，独立成 409。
        RuntimeError::UploadRaced => StatusCode::CONFLICT,
        RuntimeError::InvalidNavigation
        | RuntimeError::InvalidNotification
        | RuntimeError::InvalidUpload
        | RuntimeError::InvalidMessage => StatusCode::BAD_REQUEST,
        RuntimeError::Navigation(MountError::NotFound) => StatusCode::NOT_FOUND,
        RuntimeError::Navigation(_) => StatusCode::UNPROCESSABLE_ENTITY,
        RuntimeError::ResourceLimit { .. } => StatusCode::PAYLOAD_TOO_LARGE,
        RuntimeError::ConnectRequired => StatusCode::BAD_REQUEST,
        RuntimeError::Entropy | RuntimeError::SessionNotFound | RuntimeError::TokenCollision => {
            StatusCode::INTERNAL_SERVER_ERROR
        }
        RuntimeError::UnsupportedKind | RuntimeError::Component(_) | RuntimeError::Upload(_) => {
            StatusCode::UNPROCESSABLE_ENTITY
        }
        RuntimeError::UploadUnavailable => StatusCode::SERVICE_UNAVAILABLE,
        RuntimeError::InvalidResponse(_) | RuntimeError::Serialization(_) => {
            StatusCode::INTERNAL_SERVER_ERROR
        }
        RuntimeError::Addressing => StatusCode::SERVICE_UNAVAILABLE,
    }
}

pub(super) fn reject_app_error(error: crate::Reject) -> AppErr {
    AppErr::new(
        StatusCode::SERVICE_UNAVAILABLE,
        format!("Livewire connection rejected output: {error:?}"),
    )
}
