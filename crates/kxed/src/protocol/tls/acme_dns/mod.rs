mod cloudflare;
#[cfg(feature = "tls-acme-route53")]
pub(super) mod route53;
#[cfg(feature = "tls-acme-route53")]
mod route53_http;
#[cfg(all(test, feature = "tls-acme-route53"))]
mod route53_tests;
#[cfg(feature = "tls-acme-route53")]
mod route53_xml;
#[cfg(feature = "tls-acme-route53")]
pub(super) mod sigv4;
mod webhook;

use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

pub(super) const DEFAULT_CLOUDFLARE_API_BASE: &str = "https://api.cloudflare.com/client/v4";
#[cfg(feature = "tls-acme-route53")]
pub(super) const DEFAULT_ROUTE53_API_BASE: &str = "https://route53.amazonaws.com";
const DNS_HTTP_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DnsProvider {
    Cloudflare,
    Webhook,
    #[cfg(feature = "tls-acme-route53")]
    Route53,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Dns01Config {
    pub(super) provider: DnsProvider,
    pub(super) api_token: Option<String>,
    pub(super) zone_id: Option<String>,
    pub(super) api_base_url: Option<String>,
    pub(super) webhook_url: Option<String>,
    #[cfg(feature = "tls-acme-route53")]
    pub(super) aws_access_key_id: Option<String>,
    #[cfg(feature = "tls-acme-route53")]
    pub(super) aws_secret_access_key: Option<String>,
    #[cfg(feature = "tls-acme-route53")]
    pub(super) aws_session_token: Option<String>,
    #[cfg(feature = "tls-acme-route53")]
    pub(super) aws_region: Option<String>,
    #[cfg(feature = "tls-acme-route53")]
    pub(super) change_poll_interval: Option<Duration>,
    pub(super) propagation_wait: Duration,
}

impl fmt::Debug for Dns01Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut s = f.debug_struct("Dns01Config");
        s.field("provider", &self.provider)
            .field("api_token", &self.api_token.as_ref().map(|_| "<redacted>"))
            .field("zone_id", &self.zone_id)
            .field("api_base_url", &self.api_base_url)
            .field("webhook_url", &self.webhook_url);
        #[cfg(feature = "tls-acme-route53")]
        s.field(
            "aws_access_key_id",
            &self.aws_access_key_id.as_ref().map(|_| "<redacted>"),
        )
        .field(
            "aws_secret_access_key",
            &self.aws_secret_access_key.as_ref().map(|_| "<redacted>"),
        )
        .field(
            "aws_session_token",
            &self.aws_session_token.as_ref().map(|_| "<redacted>"),
        )
        .field("aws_region", &self.aws_region)
        .field("change_poll_interval", &self.change_poll_interval);
        s.field("propagation_wait", &self.propagation_wait).finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CloudflareRecordRef {
    pub(super) zone_id: String,
    pub(super) record_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DnsChallengeGroup {
    pub(super) domains: Vec<String>,
    pub(super) fqdn: String,
    pub(super) values: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DnsChallengeRecord {
    pub(super) domains: Vec<String>,
    pub(super) fqdn: String,
    pub(super) values: Vec<String>,
    pub(super) cloudflare: Vec<CloudflareRecordRef>,
    #[cfg(feature = "tls-acme-route53")]
    pub(super) route53: Option<route53::Route53RecordRef>,
}

pub(super) struct Dns01Client {
    pub(super) http: reqwest::Client,
    pub(super) config: Dns01Config,
}

impl Dns01Client {
    pub(super) fn new(config: Dns01Config) -> Result<Self, String> {
        let options = kxed_runtime::http_client::OutboundHttpOptions::default()
            .with_timeout(DNS_HTTP_TIMEOUT);
        let http = kxed_runtime::http_client::build_client(&options)
            .map_err(|error| format!("ACME DNS-01 HTTP client init failed: {error}"))?;
        Ok(Self { http, config })
    }

    pub(super) fn propagation_wait(&self) -> Duration {
        self.config.propagation_wait
    }

    pub(super) async fn present_group(
        &self,
        group: &DnsChallengeGroup,
    ) -> Result<DnsChallengeRecord, String> {
        let mut record = DnsChallengeRecord {
            domains: group.domains.clone(),
            fqdn: group.fqdn.clone(),
            values: group.values.clone(),
            cloudflare: Vec::new(),
            #[cfg(feature = "tls-acme-route53")]
            route53: None,
        };
        match self.config.provider {
            DnsProvider::Cloudflare => {
                let domain = group.domains.first().map(String::as_str).unwrap_or("");
                record.cloudflare = self
                    .cf_present_group(domain, &group.fqdn, &group.values)
                    .await?;
            }
            DnsProvider::Webhook => {
                self.webhook_present_group(group).await?;
            }
            #[cfg(feature = "tls-acme-route53")]
            DnsProvider::Route53 => {
                record.route53 = Some(self.r53_present_group(&group.fqdn, &group.values).await?);
            }
        }
        Ok(record)
    }

    #[cfg(test)]
    pub(super) async fn present(
        &self,
        domain: &str,
        value: &str,
    ) -> Result<DnsChallengeRecord, String> {
        let normalized = normalize_domain(domain);
        let group = DnsChallengeGroup {
            fqdn: challenge_fqdn(&normalized),
            domains: vec![normalized],
            values: vec![value.to_owned()],
        };
        self.present_group(&group).await
    }

    pub(super) async fn cleanup(&self, record: &DnsChallengeRecord) -> Result<(), String> {
        match self.config.provider {
            DnsProvider::Cloudflare => self.cf_cleanup_group(&record.cloudflare).await,
            DnsProvider::Webhook => self.webhook_cleanup_group(record).await,
            #[cfg(feature = "tls-acme-route53")]
            DnsProvider::Route53 => {
                let Some(ref r53_ref) = record.route53 else {
                    return Ok(());
                };
                self.r53_cleanup_group(r53_ref, &record.values).await
            }
        }
    }

    pub(super) async fn cleanup_all(&self, records: &[DnsChallengeRecord]) {
        for record in records {
            if let Err(error) = self.cleanup(record).await {
                tracing::warn!(
                    target: "kxed::runtime",
                    category = "tls",
                    domains = ?record.domains,
                    fqdn = %record.fqdn,
                    error = %error,
                    "ACME DNS-01 TXT cleanup failed"
                );
            }
        }
    }
}

/// 按规范化后的 `_acme-challenge.<domain>` 聚合待写 TXT 值，去重并保留域名列表。
pub(super) fn group_dns01_challenges(pending: &[(String, String)]) -> Vec<DnsChallengeGroup> {
    let mut grouped: BTreeMap<String, DnsChallengeGroup> = BTreeMap::new();
    for (raw_domain, value) in pending {
        let domain = normalize_domain(raw_domain);
        let fqdn = challenge_fqdn(&domain);
        let entry = grouped
            .entry(fqdn.clone())
            .or_insert_with(|| DnsChallengeGroup {
                domains: Vec::new(),
                fqdn,
                values: Vec::new(),
            });
        if !entry.domains.contains(&domain) {
            entry.domains.push(domain);
        }
        if !entry.values.contains(value) {
            entry.values.push(value.clone());
        }
    }
    grouped.into_values().collect()
}

pub(super) fn challenge_fqdn(domain: &str) -> String {
    let normalized = normalize_domain(domain);
    let stripped = normalized.strip_prefix("*.").unwrap_or(&normalized);
    format!("_acme-challenge.{stripped}")
}

pub(super) fn candidate_zones(domain: &str) -> Vec<String> {
    let normalized = normalize_domain(domain);
    let stripped = normalized.strip_prefix("*.").unwrap_or(&normalized);
    let labels: Vec<&str> = stripped.split('.').filter(|s| !s.is_empty()).collect();
    if labels.len() < 2 {
        return Vec::new();
    }
    (0..labels.len() - 1)
        .map(|start| labels[start..].join("."))
        .collect()
}

pub(super) fn normalize_domain(domain: &str) -> String {
    domain.trim().trim_end_matches('.').to_ascii_lowercase()
}
