//! CloudFront 多租户分配的租户客户端：租户增删改、参数切换、托管证书、连接组与清缓存，基于 [`crate::aws_sigv4::AwsSigner`] 签名。
//! 多租户分配本身、CloudFront Function 与缓存策略由基础设施管理，不在这里创建。
//! 用法见仓库手册 `crates/plugins/docs/CLOUDFRONT.md`。

mod api;
mod error;
mod kvs;
mod listing;
mod model;
mod ops;
mod xml;

pub use error::{CloudFrontError, CloudFrontErrorKind};
pub use kvs::{CloudFrontKvsClient, KvsDescription, KvsPage};
pub use listing::{DnsConfigurationCheck, TenantFilter, TenantPage};
pub use model::{
    CloudFrontETag, ConnectionGroup, Invalidation, ManagedCertificateDetails,
    ManagedCertificateRequest, Tenant, TenantDomain, TenantSpec, TenantUpdate, ValidationToken,
    ValidationTokenHost,
};

use crate::aws_sigv4::{AwsCredentials, AwsSigner};
use kxed_runtime::http_client::{build_client, OutboundHttpOptions};
use std::time::Duration;

const HTTP_TIMEOUT: Duration = Duration::from_secs(30);

/// CloudFront 是全局服务，签名区域固定为 `us-east-1`。
pub struct CloudFrontClient {
    signer: AwsSigner,
    http: reqwest::Client,
    api_base_url: String,
    retry_base: Duration,
    poll_interval: Duration,
}

impl CloudFrontClient {
    pub fn new(credentials: AwsCredentials) -> Result<Self, CloudFrontError> {
        Self::with_timeout(credentials, HTTP_TIMEOUT)
    }

    /// 指定单次 HTTP 请求超时。
    pub fn with_timeout(
        credentials: AwsCredentials,
        timeout: Duration,
    ) -> Result<Self, CloudFrontError> {
        let http =
            build_client(&OutboundHttpOptions::default().with_timeout(timeout)).map_err(|e| {
                CloudFrontError::new(
                    CloudFrontErrorKind::Unavailable,
                    format!("CloudFront HTTP client init failed: {e}"),
                )
            })?;
        Ok(Self {
            signer: AwsSigner::new(credentials, "us-east-1", "cloudfront"),
            http,
            api_base_url: api::DEFAULT_BASE_URL.to_owned(),
            retry_base: Duration::from_millis(500),
            poll_interval: Duration::from_secs(5),
        })
    }

    /// 改 API 地址，用于本地替身服务。
    #[must_use]
    pub fn with_api_base_url(mut self, url: impl Into<String>) -> Self {
        self.api_base_url = url.into();
        self
    }

    /// 改重试退避起点与 `wait_*` 的轮询间隔。
    #[must_use]
    pub fn with_intervals(mut self, retry_base: Duration, poll_interval: Duration) -> Self {
        self.retry_base = retry_base;
        self.poll_interval = poll_interval;
        self
    }
}

impl std::fmt::Debug for CloudFrontClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CloudFrontClient")
            .field("api_base_url", &self.api_base_url)
            .finish_non_exhaustive()
    }
}
