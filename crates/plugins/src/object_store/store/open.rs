//! 按配置打开的两种后端：本机目录与 S3 兼容存储。

use super::ObjectStoreClient;
use crate::object_store::LocalStoreConfig;
#[cfg(feature = "object-store-s3")]
use crate::object_store::S3Config;
#[cfg(feature = "object-store-s3")]
use kxed_core::ExposeSecret;
use kxed_core::{ConfigError, ConfigSection};
use object_store::local::LocalFileSystem;
use std::sync::Arc;
#[cfg(feature = "object-store-s3")]
use std::time::Duration;

#[cfg(feature = "object-store-s3")]
const S3_MIN_ATTEMPT_TIMEOUT: Duration = Duration::from_millis(500);
#[cfg(feature = "object-store-s3")]
const S3_MAX_RETRIES: usize = 3;
#[cfg(feature = "object-store-s3")]
const S3_RETRY_INIT_BACKOFF: Duration = Duration::from_millis(100);
#[cfg(feature = "object-store-s3")]
const S3_RETRY_MAX_BACKOFF: Duration = Duration::from_secs(2);
#[cfg(feature = "object-store-s3")]
const S3_RETRY_MIN_BACKOFF: Duration = Duration::from_millis(1);

#[cfg(feature = "object-store-s3")]
#[derive(Debug, Clone)]
pub(crate) struct S3LayerTimeouts {
    pub(crate) per_attempt_timeout: Duration,
    pub(crate) retry: object_store::RetryConfig,
}

#[cfg(feature = "object-store-s3")]
pub(crate) fn s3_layer_timeouts(total_timeout: Duration) -> S3LayerTimeouts {
    let per_attempt_timeout = (total_timeout / 2)
        .max(S3_MIN_ATTEMPT_TIMEOUT)
        .min(total_timeout);
    let max_backoff = (total_timeout / 4)
        .min(S3_RETRY_MAX_BACKOFF)
        .max(S3_RETRY_MIN_BACKOFF);
    let init_backoff = S3_RETRY_INIT_BACKOFF
        .min(max_backoff)
        .max(S3_RETRY_MIN_BACKOFF);
    let retry = object_store::RetryConfig {
        backoff: object_store::BackoffConfig {
            init_backoff,
            max_backoff,
            base: 2.0,
        },
        max_retries: S3_MAX_RETRIES,
        retry_timeout: total_timeout,
    };
    S3LayerTimeouts {
        per_attempt_timeout,
        retry,
    }
}

impl ObjectStoreClient {
    /// 进程内存里的存储，供本机开发与测试使用：对象随进程退出消失，多进程之间不共享，不能签名 URL。
    /// 集群里要经 `fabric.allow_process_local = ["object_store"]` 承认才能启动。
    pub fn memory() -> Self {
        let store = Arc::new(object_store::memory::InMemory::new());
        Self {
            multipart: Some(store.clone()),
            process_local: true,
            sorted_listing: true,
            backend: "memory",
            bucket: Arc::from("memory"),
            ..Self::new(store)
        }
    }

    /// 本机目录 `root` 下的存储，`object_store.local.root` 走这里：目录不存在时创建，每次写入 fsync 后才返回；建不成目录是配置错误。
    /// 对象只在这台机器上，不能签名 URL；集群里要经 `fabric.allow_process_local = ["object_store"]` 承认才能启动。
    pub fn local(root: impl AsRef<std::path::Path>) -> Result<Self, ConfigError> {
        Self::local_at(root.as_ref(), true)
    }

    /// `create` 为假时（只读 disk）不建目录，目录不存在同样是配置错误。
    pub(crate) fn local_at(root: &std::path::Path, create: bool) -> Result<Self, ConfigError> {
        let created = if create {
            std::fs::create_dir_all(root)
        } else {
            Ok(())
        };
        let opened = created
            .and_then(|()| std::fs::canonicalize(root))
            .and_then(|absolute| {
                let local =
                    LocalFileSystem::new_with_prefix(&absolute).map_err(std::io::Error::other)?;
                Ok((local, absolute))
            });
        let (local, absolute) = opened.map_err(|error| {
            ConfigError::section(
                LocalStoreConfig::NAMESPACE,
                format!(
                    "root {} cannot be used as the object directory: {error}",
                    root.display()
                ),
            )
        })?;
        Ok(Self {
            process_local: true,
            local_root: Some(absolute),
            backend: "local",
            bucket: Arc::from("local"),
            ..Self::new(Arc::new(local.with_fsync(true)))
        })
    }

    /// 按 `object_store.s3.*` 建 S3 客户端，同一个客户端兼作 URL 签名器。
    #[cfg(feature = "object-store-s3")]
    pub fn s3(settings: &S3Config) -> Result<Self, ConfigError> {
        settings.validate()?;
        let layer_timeouts = s3_layer_timeouts(settings.timeout);
        // Layer 顺序：外层总超时(bounded) -> 内层有限重试(RetryConfig) -> 单次尝试超时(ClientOptions)。
        // 单次尝试超时须小于外层总超时，避免首次尝试超时直接被 bounded 截断导致内层重试失效。
        // with_client_options 整体替换客户端选项，allow_http 也存在其中，必须排在它之后设置。
        let mut builder = object_store::aws::AmazonS3Builder::new()
            .with_client_options(
                object_store::ClientOptions::new().with_timeout(layer_timeouts.per_attempt_timeout),
            )
            .with_retry(layer_timeouts.retry)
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
            ConfigError::section(
                S3Config::NAMESPACE,
                "could not build an S3 client: check bucket, region and endpoint",
            )
        })?);
        Ok(Self {
            signer: Some(s3.clone()),
            multipart: Some(s3.clone()),
            timeout: settings.timeout,
            sorted_listing: true,
            backend: "s3",
            bucket: Arc::from(settings.bucket.as_str()),
            ..Self::new(s3)
        })
    }
}

#[cfg(all(test, feature = "object-store-s3"))]
mod tests {
    use super::{S3_MAX_RETRIES, S3_MIN_ATTEMPT_TIMEOUT, s3_layer_timeouts};
    use crate::object_store::{ObjectStoreClient, S3Config};
    use std::time::Duration;

    #[test]
    fn very_short_timeouts_stay_within_outer_budget() {
        for total in [
            Duration::ZERO,
            Duration::from_millis(100),
            Duration::from_millis(300),
            S3_MIN_ATTEMPT_TIMEOUT,
        ] {
            let plan = s3_layer_timeouts(total);
            assert!(plan.per_attempt_timeout <= total, "total={total:?}");
            assert!(plan.retry.retry_timeout <= total, "total={total:?}");
            assert!(plan.retry.max_retries > 0);
            assert!(plan.retry.max_retries <= S3_MAX_RETRIES);
            assert!(!plan.retry.backoff.init_backoff.is_zero());
            assert!(plan.retry.backoff.init_backoff <= plan.retry.backoff.max_backoff);
        }
    }

    #[test]
    fn normal_and_long_timeouts_leave_room_for_at_least_one_retry() {
        for total in [
            Duration::from_secs(1),
            Duration::from_secs(10),
            Duration::from_secs(60),
            Duration::from_secs(300),
        ] {
            let plan = s3_layer_timeouts(total);
            assert!(plan.per_attempt_timeout >= S3_MIN_ATTEMPT_TIMEOUT);
            assert!(plan.per_attempt_timeout <= total / 2);
            assert!(plan.per_attempt_timeout < total);
            assert!(plan.retry.retry_timeout <= total);
            assert_eq!(plan.retry.max_retries, S3_MAX_RETRIES);
            assert!(
                plan.per_attempt_timeout + plan.retry.backoff.init_backoff < total,
                "first attempt timeout plus initial backoff must fit within outer budget for {total:?}"
            );
        }
    }

    #[test]
    fn s3_client_builder_applies_layer_timeouts_and_keeps_outer_timeout() {
        let config = S3Config::default()
            .with_bucket("demo-bucket")
            .with_region("us-east-1")
            .with_endpoint("http://127.0.0.1:9000")
            .with_allow_http(true)
            .with_timeout(Duration::from_secs(12));
        let client = ObjectStoreClient::s3(&config).expect("s3 client should build");
        assert_eq!(client.timeout(), Duration::from_secs(12));
    }
}
