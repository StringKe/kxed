use super::alidns::{AliDns, AliDnsConfig};
use super::cloudflare::{CloudflareConfig, CloudflareDns};
use super::route53::{Route53Config, Route53Dns};
use super::{DnsDeleteOutcome, DnsError, DnsOwner, DnsRecordKey, DnsRecordSpec, DnsWriteOutcome};
use kxed_runtime::http_client::{build_client, OutboundHttpOptions};
use std::time::Duration;

const HTTP_TIMEOUT: Duration = Duration::from_secs(30);

enum Backend {
    Cloudflare(CloudflareDns),
    Route53(Route53Dns),
    AliDns(AliDns),
}

/// 面向一个 DNS 服务商账号的记录写入客户端。
///
/// 凭据只来自构造参数，`Debug` 与错误信息不含明文。每次调用独立，无本地状态，可在任务间共享。
pub struct DnsRecordClient {
    backend: Backend,
}

impl DnsRecordClient {
    pub fn cloudflare(config: CloudflareConfig) -> Result<Self, DnsError> {
        Ok(Self {
            backend: Backend::Cloudflare(CloudflareDns::new(http()?, config)),
        })
    }

    pub fn route53(config: Route53Config) -> Result<Self, DnsError> {
        Ok(Self {
            backend: Backend::Route53(Route53Dns::new(http()?, config)),
        })
    }

    pub fn alidns(config: AliDnsConfig) -> Result<Self, DnsError> {
        Ok(Self {
            backend: Backend::AliDns(AliDns::new(http()?, config)),
        })
    }

    /// 让记录集收敛到 `spec`：不存在则建，本 owner 的不同则改，相同则不动。
    ///
    /// 同名同类型记录集含他人记录时返回 [`DnsError::Conflict`] 且不做任何改动。
    pub async fn upsert(&self, spec: &DnsRecordSpec) -> Result<DnsWriteOutcome, DnsError> {
        match &self.backend {
            Backend::Cloudflare(b) => b.upsert(spec).await,
            Backend::Route53(b) => b.upsert(spec).await,
            Backend::AliDns(b) => b.upsert(spec).await,
        }
    }

    /// 删除本 owner 的记录集；记录不存在返回 `Absent`，含他人记录时返回 `Conflict`。
    pub async fn delete(
        &self,
        key: &DnsRecordKey,
        owner: &DnsOwner,
    ) -> Result<DnsDeleteOutcome, DnsError> {
        match &self.backend {
            Backend::Cloudflare(b) => b.delete(key, owner).await,
            Backend::Route53(b) => b.delete(key, owner).await,
            Backend::AliDns(b) => b.delete(key, owner).await,
        }
    }

    /// 读取托管区里某个名字的 CNAME 目标（规范化小写、无结尾点），没有则 `None`。
    pub async fn find_cname(
        &self,
        name: &str,
        zone: Option<&str>,
    ) -> Result<Option<String>, DnsError> {
        match &self.backend {
            Backend::Cloudflare(b) => b.find_cname(name, zone).await,
            Backend::Route53(b) => b.find_cname(name, zone).await,
            Backend::AliDns(b) => b.find_cname(name, zone).await,
        }
    }
}

impl std::fmt::Debug for DnsRecordClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let provider = match &self.backend {
            Backend::Cloudflare(_) => "cloudflare",
            Backend::Route53(_) => "route53",
            Backend::AliDns(_) => "alidns",
        };
        f.debug_struct("DnsRecordClient")
            .field("provider", &provider)
            .finish()
    }
}

fn http() -> Result<reqwest::Client, DnsError> {
    build_client(&OutboundHttpOptions::default().with_timeout(HTTP_TIMEOUT))
        .map_err(|e| DnsError::Unavailable(format!("DNS HTTP client init failed: {e}")))
}
