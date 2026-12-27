use kxed_core::http::StatusCode;
use kxed_core::{AppErr, CallFailure, FailureClass, call_failure_status};

#[non_exhaustive]
#[derive(Debug, thiserror::Error)]
pub enum ObjectStoreError {
    #[error("object store request timed out")]
    TimedOut,
    /// 句柄由 `ObjectStoreClient::new` 构造且没有 `with_signer`，属于接线错误。
    #[error("this object store cannot sign URLs")]
    Unsigned,
    /// 这个 `ObjectStoreClient` 句柄的读缓冲额度（`object_store.read_buffer_bytes`）已被同时进行的下载占满，或分片上传第一次写入时写缓冲额度（`object_store.write_buffer_bytes`）在 `timeout` 内等不到，稍后重试。
    #[error("object store buffer is full")]
    Busy,
    /// 写入、删除、复制、改名或签写入 URL 落在 `object_store.disks.<name>.read_only = true` 的 disk 上，属于接线错误。
    #[error("this object store disk is read-only")]
    ReadOnly,
    /// `disk` 的主存储已写入，写到它的 `mirror_to` 镜像失败，且 `mirror_policy = "fail"`；主存储不回滚。
    #[error("object store mirror {disk:?} write failed: {source}")]
    Mirror {
        disk: String,
        source: Box<ObjectStoreError>,
    },
    /// `variant` 的原图不是支持的图片格式、解码失败，或超过字节与像素上限；输入问题，重试不会成功。
    #[error("object is not a supported image")]
    InvalidImage,
    /// 非幂等提交类写操作（`ObjectWriter::finish` 合并阶段、`put_create`、`rename`、TUS `complete_multipart`）超过 `timeout`：存储端可能已经生效，也可能没有。
    #[error("object store commit outcome is unknown")]
    CommitUnknown,
    #[error(transparent)]
    Store(object_store::Error),
}

impl ObjectStoreError {
    /// 超时、读缓冲额度占满与 `Generic`（5xx 与连接失败重试后都归到这里）是暂时不可用，其余是这次请求的终局结论。
    /// 本机目录没有写权限也报 `Generic`，重试不会成功，按终局处理；卷写满仍是暂不可用。
    pub fn is_unavailable(&self) -> bool {
        match self {
            Self::TimedOut | Self::Busy => true,
            Self::Store(error @ object_store::Error::Generic { .. }) => {
                !is_permission_denied(error)
            }
            _ => false,
        }
    }

    pub fn is_not_found(&self) -> bool {
        matches!(self, Self::Store(object_store::Error::NotFound { .. }))
    }
}

/// `LocalFileSystem` 的错误类型不公开，只能沿 `source()` 链找到底层的 `io::Error`。
fn is_permission_denied(error: &object_store::Error) -> bool {
    let mut cause = std::error::Error::source(error);
    while let Some(current) = cause {
        if let Some(io) = current.downcast_ref::<std::io::Error>() {
            return io.kind() == std::io::ErrorKind::PermissionDenied;
        }
        cause = current.source();
    }
    false
}

impl CallFailure for ObjectStoreError {
    fn code(&self) -> &'static str {
        if matches!(self, Self::Busy) {
            "object_store_busy"
        } else if matches!(self, Self::ReadOnly) {
            "object_store_write_forbidden"
        } else if matches!(self, Self::Mirror { .. }) {
            "object_store_mirror_failed"
        } else if matches!(self, Self::InvalidImage) {
            "object_store_invalid_image"
        } else if matches!(self, Self::CommitUnknown) {
            "object_store_commit_unknown"
        } else if self.is_unavailable() {
            "object_store_unavailable"
        } else if self.is_not_found() {
            "object_store_not_found"
        } else {
            "object_store_failed"
        }
    }

    fn class(&self) -> FailureClass {
        if self.is_unavailable() {
            FailureClass::NotExecuted
        } else if matches!(self, Self::CommitUnknown) {
            FailureClass::Indeterminate
        } else {
            FailureClass::Settled
        }
    }
}

/// 响应体用固定文案：存储错误可能带 bucket 与端点。
impl From<ObjectStoreError> for AppErr {
    #[track_caller]
    fn from(error: ObjectStoreError) -> Self {
        let message = if matches!(error, ObjectStoreError::Busy) {
            "object store is busy"
        } else if error.is_unavailable() {
            "object store is unavailable"
        } else if error.is_not_found() {
            "object not found"
        } else if matches!(error, ObjectStoreError::InvalidImage) {
            return AppErr::unprocessable("object is not a supported image")
                .with_code(error.code())
                .with_failure(&error);
        } else if matches!(error, ObjectStoreError::CommitUnknown) {
            return AppErr::new(
                StatusCode::GATEWAY_TIMEOUT,
                "object store commit outcome is unknown",
            )
            .with_code(error.code())
            .with_failure(&error);
        } else {
            return AppErr::internal(&error)
                .with_code(error.code())
                .with_failure(&error);
        };
        AppErr::new(call_failure_status(&error, StatusCode::NOT_FOUND), message)
            .with_code(error.code())
            .with_failure(&error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store_error(error: object_store::Error) -> ObjectStoreError {
        ObjectStoreError::Store(error)
    }

    #[test]
    fn errors_map_to_coded_responses_by_failure_class() {
        let generic = store_error(object_store::Error::Generic {
            store: "S3",
            source: "endpoint s3.internal:9000 refused".into(),
        });
        let missing = store_error(object_store::Error::NotFound {
            path: "secret-bucket/a".to_owned(),
            source: "missing".into(),
        });
        let denied = store_error(object_store::Error::PermissionDenied {
            path: "secret-bucket/a".to_owned(),
            source: "denied".into(),
        });
        let unwritable = store_error(object_store::Error::Generic {
            store: "LocalFileSystem",
            source: Box::new(std::io::Error::from(std::io::ErrorKind::PermissionDenied)),
        });
        let full = store_error(object_store::Error::Generic {
            store: "LocalFileSystem",
            source: Box::new(std::io::Error::from(std::io::ErrorKind::StorageFull)),
        });
        let cases = [
            (
                unwritable,
                StatusCode::INTERNAL_SERVER_ERROR,
                "object_store_failed",
                FailureClass::Settled,
            ),
            (
                full,
                StatusCode::SERVICE_UNAVAILABLE,
                "object_store_unavailable",
                FailureClass::NotExecuted,
            ),
            (
                ObjectStoreError::TimedOut,
                StatusCode::SERVICE_UNAVAILABLE,
                "object_store_unavailable",
                FailureClass::NotExecuted,
            ),
            (
                generic,
                StatusCode::SERVICE_UNAVAILABLE,
                "object_store_unavailable",
                FailureClass::NotExecuted,
            ),
            (
                missing,
                StatusCode::NOT_FOUND,
                "object_store_not_found",
                FailureClass::Settled,
            ),
            (
                denied,
                StatusCode::INTERNAL_SERVER_ERROR,
                "object_store_failed",
                FailureClass::Settled,
            ),
            (
                ObjectStoreError::Busy,
                StatusCode::SERVICE_UNAVAILABLE,
                "object_store_busy",
                FailureClass::NotExecuted,
            ),
            (
                ObjectStoreError::Unsigned,
                StatusCode::INTERNAL_SERVER_ERROR,
                "object_store_failed",
                FailureClass::Settled,
            ),
            (
                ObjectStoreError::Mirror {
                    disk: "archive".to_owned(),
                    source: Box::new(ObjectStoreError::TimedOut),
                },
                StatusCode::INTERNAL_SERVER_ERROR,
                "object_store_mirror_failed",
                FailureClass::Settled,
            ),
            (
                ObjectStoreError::ReadOnly,
                StatusCode::INTERNAL_SERVER_ERROR,
                "object_store_write_forbidden",
                FailureClass::Settled,
            ),
            (
                ObjectStoreError::InvalidImage,
                StatusCode::UNPROCESSABLE_ENTITY,
                "object_store_invalid_image",
                FailureClass::Settled,
            ),
            (
                ObjectStoreError::CommitUnknown,
                StatusCode::GATEWAY_TIMEOUT,
                "object_store_commit_unknown",
                FailureClass::Indeterminate,
            ),
        ];
        for (error, status, code, class) in cases {
            assert_eq!(CallFailure::code(&error), code);
            assert_eq!(error.class(), class);
            let response = AppErr::from(error);
            assert_eq!(response.status(), status);
            assert_eq!(response.code(), Some(code));
            assert_eq!(response.class(), class);
            assert!(!response.to_string().contains("secret-bucket"));
            assert!(!response.to_string().contains("s3.internal"));
        }
    }
}
