//! [`ObjectStores`]：进程共享的对象存储句柄。所有请求都经 [`ObjectStores::bounded`] 套上
//! `timeout`，存储挂起时调用方得到 [`ObjectStoreError::TimedOut`]，不会无限等待。

use crate::S3Settings;
use axum::http::StatusCode;
use bytes::Bytes;
use kxed_core::{call_failure_status, AppErr, CallFailure, ExposeSecret, FailureClass};
use object_store::path::Path;
use object_store::signer::Signer;
use object_store::{ObjectStore, ObjectStoreExt, PutPayload, PutResult};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub struct ObjectStores {
    store: Arc<dyn ObjectStore>,
    signer: Option<Arc<dyn Signer>>,
    timeout: Duration,
}

impl std::fmt::Debug for ObjectStores {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ObjectStores")
            .field("store", &self.store.to_string())
            .field("signs_urls", &self.signer.is_some())
            .field("timeout", &self.timeout)
            .finish()
    }
}

impl ObjectStores {
    /// 任意 `ObjectStore`，不能签名 URL；`ObjectStorePlugin::with_stores` 用它接入自建存储或测试替身。
    pub fn new(store: Arc<dyn ObjectStore>) -> Self {
        Self {
            store,
            signer: None,
            timeout: DEFAULT_TIMEOUT,
        }
    }

    /// 按 `object_store.s3.*` 建 S3 客户端，同一个客户端兼作 URL 签名器。
    pub fn s3(settings: &S3Settings) -> Result<Self, String> {
        kxed_core::ConfigSection::validate(settings).map_err(|error| error.to_string())?;
        // with_client_options 整体替换客户端选项，allow_http 也存在其中，必须排在它之后设置。
        let mut builder = object_store::aws::AmazonS3Builder::new()
            .with_client_options(object_store::ClientOptions::new().with_timeout(settings.timeout))
            .with_bucket_name(&settings.bucket)
            .with_region(&settings.region)
            .with_allow_http(settings.allow_http)
            .with_virtual_hosted_style_request(settings.virtual_hosted_style);
        if !settings.endpoint.is_empty() {
            builder = builder.with_endpoint(&settings.endpoint);
        }
        let key_id = settings.access_key_id.expose_secret();
        let secret = settings.secret_access_key.expose_secret();
        if !key_id.is_empty() || !secret.is_empty() {
            builder = builder
                .with_access_key_id(key_id)
                .with_secret_access_key(secret);
        }
        // 构建错误可能带上配置值，只报类别，不回显凭据。
        let s3 = Arc::new(builder.build().map_err(|_| {
            "object_store.s3 could not build an S3 client: check bucket, region and endpoint"
                .to_string()
        })?);
        Ok(Self {
            store: s3.clone(),
            signer: Some(s3),
            timeout: settings.timeout,
        })
    }

    #[must_use]
    pub fn with_signer(mut self, signer: Arc<dyn Signer>) -> Self {
        self.signer = Some(signer);
        self
    }

    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// 底层存储，用于本句柄没有包装的操作；调用方自己用 [`Self::bounded`] 限时。
    pub fn store(&self) -> &Arc<dyn ObjectStore> {
        &self.store
    }

    /// 能签名限时下载 URL 的存储才有。
    pub fn signer(&self) -> Option<&Arc<dyn Signer>> {
        self.signer.as_ref()
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    pub async fn put(
        &self,
        path: &Path,
        payload: impl Into<PutPayload>,
    ) -> Result<PutResult, ObjectStoreError> {
        self.bounded(self.store.put(path, payload.into())).await
    }

    pub async fn get(&self, path: &Path) -> Result<Bytes, ObjectStoreError> {
        let result = self.bounded(self.store.get(path)).await?;
        self.bounded(result.bytes()).await
    }

    pub async fn delete(&self, path: &Path) -> Result<(), ObjectStoreError> {
        self.bounded(self.store.delete(path)).await
    }

    pub async fn bounded<T>(
        &self,
        operation: impl Future<Output = object_store::Result<T>>,
    ) -> Result<T, ObjectStoreError> {
        match tokio::time::timeout(self.timeout, operation).await {
            Ok(outcome) => outcome.map_err(ObjectStoreError::Store),
            Err(_) => Err(ObjectStoreError::TimedOut),
        }
    }

    /// 只列根目录一层：证明端点可达、凭据有效、bucket 存在，不读对象内容。
    pub(crate) async fn probe(&self) -> Result<(), ObjectStoreError> {
        self.bounded(self.store.list_with_delimiter(None))
            .await
            .map(|_| ())
    }
}

#[non_exhaustive]
#[derive(Debug, thiserror::Error)]
pub enum ObjectStoreError {
    #[error("object store request timed out")]
    TimedOut,
    #[error(transparent)]
    Store(object_store::Error),
}

impl ObjectStoreError {
    /// 超时与 `Generic`（5xx 与连接失败重试后都归到这里）是存储暂时不可用，其余是这次请求的终局结论。
    pub fn is_unavailable(&self) -> bool {
        matches!(
            self,
            Self::TimedOut | Self::Store(object_store::Error::Generic { .. })
        )
    }

    pub fn is_not_found(&self) -> bool {
        matches!(self, Self::Store(object_store::Error::NotFound { .. }))
    }
}

impl CallFailure for ObjectStoreError {
    fn code(&self) -> &'static str {
        if self.is_unavailable() {
            "object_store_unavailable"
        } else if self.is_not_found() {
            "object_store_not_found"
        } else {
            "object_store_error"
        }
    }

    fn class(&self) -> FailureClass {
        if self.is_unavailable() {
            FailureClass::NotExecuted
        } else {
            FailureClass::Settled
        }
    }
}

/// 响应体用固定文案：存储错误可能带 bucket 与端点。
impl From<ObjectStoreError> for AppErr {
    #[track_caller]
    fn from(error: ObjectStoreError) -> Self {
        let message = if error.is_unavailable() {
            "object store is unavailable"
        } else if error.is_not_found() {
            "object not found"
        } else {
            return AppErr::internal(&error).with_code(error.code());
        };
        AppErr::new(call_failure_status(&error, StatusCode::NOT_FOUND), message)
            .with_code(error.code())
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
        let cases = [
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
                "object_store_error",
                FailureClass::Settled,
            ),
        ];
        for (error, status, code, class) in cases {
            assert_eq!(CallFailure::code(&error), code);
            assert_eq!(error.class(), class);
            let response = AppErr::from(error);
            assert_eq!(response.status(), status);
            assert_eq!(response.code(), Some(code));
            assert!(!response.to_string().contains("secret-bucket"));
            assert!(!response.to_string().contains("s3.internal"));
        }
    }
}
