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
