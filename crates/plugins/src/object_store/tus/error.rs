use super::protocol::{HEADER_TUS_RESUMABLE, HEADER_TUS_VERSION, TUS_VERSION};
use crate::cache::CacheError;
use crate::object_store::ObjectStoreError;
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::http::{HeaderValue, StatusCode};
use kxed_core::{AppErr, CallFailure, FailureClass};

/// TUS 1.0 checksum 扩展规定的摘要不匹配状态码（460 Checksum Mismatch）。
const STATUS_CHECKSUM_MISMATCH: u16 = 460;

#[non_exhaustive]
#[derive(Debug, thiserror::Error)]
pub enum TusError {
    #[error("invalid tus configuration: {0}")]
    InvalidConfig(String),
    #[error("unsupported Tus-Resumable version")]
    UnsupportedVersion,
    #[error("PATCH requires Content-Type: application/offset+octet-stream")]
    UnsupportedMediaType,
    #[error("invalid or missing TUS header: {0}")]
    InvalidHeader(&'static str),
    #[error("invalid Upload-Metadata header: {0}")]
    InvalidMetadata(String),
    #[error("unsupported Upload-Checksum algorithm: {0}")]
    UnsupportedChecksum(String),
    #[error("Upload-Checksum digest mismatch")]
    ChecksumMismatch,
    #[error("upload exceeds size limit of {max_bytes} bytes")]
    TooLarge { max_bytes: u64 },
    #[error("Upload-Offset conflict: expected {expected}, got {actual}")]
    OffsetConflict { expected: u64, actual: u64 },
    #[error("upload session not found or expired")]
    NotFound,
    #[error("upload forbidden: {0}")]
    Forbidden(String),
    #[error("upload rejected: {0}")]
    Rejected(String),
    #[error("upload session is busy with another concurrent write")]
    Busy,
    #[error("this object store disk is read-only")]
    ReadOnly,
    #[error("backend does not support multipart uploads for files at or above part_size")]
    MultipartUnsupported,
    #[error("tus session store is unavailable")]
    SessionUnavailable,
    #[error("tus session store failed: {0}")]
    SessionFailed(String),
    #[error(transparent)]
    Store(#[from] ObjectStoreError),
}

impl TusError {
    pub(crate) fn from_cache(error: CacheError) -> Self {
        match error {
            CacheError::LockTimeout => Self::Busy,
            CacheError::Unavailable | CacheError::Indeterminate => Self::SessionUnavailable,
            other => Self::SessionFailed(other.to_string()),
        }
    }

    pub fn status_code(&self) -> StatusCode {
        match self {
            Self::InvalidConfig(_) | Self::SessionFailed(_) => StatusCode::INTERNAL_SERVER_ERROR,
            Self::UnsupportedVersion => StatusCode::PRECONDITION_FAILED,
            Self::UnsupportedMediaType => StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Self::InvalidHeader(_)
            | Self::InvalidMetadata(_)
            | Self::UnsupportedChecksum(_)
            | Self::Rejected(_) => StatusCode::BAD_REQUEST,
            Self::ChecksumMismatch => {
                StatusCode::from_u16(STATUS_CHECKSUM_MISMATCH).unwrap_or(StatusCode::BAD_REQUEST)
            }
            Self::TooLarge { .. } => StatusCode::PAYLOAD_TOO_LARGE,
            Self::OffsetConflict { .. } => StatusCode::CONFLICT,
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::Forbidden(_) | Self::ReadOnly => StatusCode::FORBIDDEN,
            Self::Busy | Self::SessionUnavailable => StatusCode::SERVICE_UNAVAILABLE,
            Self::MultipartUnsupported => StatusCode::NOT_IMPLEMENTED,
            Self::Store(error) => store_status(error),
        }
    }
}

/// 不泄露底层存储错误里的端点与 bucket，按 `ObjectStoreError` 映射状态码。
fn store_status(error: &ObjectStoreError) -> StatusCode {
    if matches!(error, ObjectStoreError::Busy) || error.is_unavailable() {
        StatusCode::SERVICE_UNAVAILABLE
    } else if error.is_not_found() {
        StatusCode::NOT_FOUND
    } else if matches!(error, ObjectStoreError::ReadOnly) {
        StatusCode::FORBIDDEN
    } else if matches!(error, ObjectStoreError::CommitUnknown) {
        StatusCode::GATEWAY_TIMEOUT
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    }
}

impl CallFailure for TusError {
    fn code(&self) -> &'static str {
        match self {
            Self::InvalidConfig(_) => "object_store_invalid_tus_config",
            Self::UnsupportedVersion => "object_store_tus_version_unsupported",
            Self::UnsupportedMediaType => "object_store_tus_media_type_unsupported",
            Self::InvalidHeader(_) => "object_store_invalid_tus_header",
            Self::InvalidMetadata(_) => "object_store_invalid_tus_metadata",
            Self::UnsupportedChecksum(_) => "object_store_tus_checksum_unsupported",
            Self::ChecksumMismatch => "object_store_tus_checksum_mismatch",
            Self::TooLarge { .. } => "object_store_tus_too_large",
            Self::OffsetConflict { .. } => "object_store_tus_offset_conflict",
            Self::NotFound => "object_store_tus_not_found",
            Self::Forbidden(_) => "object_store_tus_forbidden",
            Self::Rejected(_) => "object_store_tus_rejected",
            Self::Busy => "object_store_tus_busy",
            Self::ReadOnly => "object_store_write_forbidden",
            Self::MultipartUnsupported => "object_store_tus_multipart_unsupported",
            Self::SessionUnavailable => "object_store_tus_unavailable",
            Self::SessionFailed(_) => "object_store_tus_failed",
            Self::Store(error) => error.code(),
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Busy | Self::SessionUnavailable => FailureClass::NotExecuted,
            Self::Store(error) => error.class(),
            _ => FailureClass::Settled,
        }
    }
}

impl From<TusError> for AppErr {
    #[track_caller]
    fn from(error: TusError) -> Self {
        if let TusError::Store(store) = error {
            return AppErr::from(store);
        }
        let status = error.status_code();
        let code = error.code();
        let message = match &error {
            TusError::InvalidConfig(_) | TusError::SessionFailed(_) => {
                "tus upload service failed".to_owned()
            }
            other => other.to_string(),
        };
        AppErr::new(status, message)
            .with_code(code)
            .with_failure(&error)
    }
}

impl IntoResponse for TusError {
    fn into_response(self) -> Response {
        let unsupported_version = matches!(self, Self::UnsupportedVersion);
        let mut response = AppErr::from(self).into_response();
        let headers = response.headers_mut();
        headers.insert(HEADER_TUS_RESUMABLE, HeaderValue::from_static(TUS_VERSION));
        if unsupported_version {
            headers.insert(HEADER_TUS_VERSION, HeaderValue::from_static(TUS_VERSION));
        }
        response
    }
}
