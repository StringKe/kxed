use serde::{Deserialize, Serialize};
use std::fmt;
use std::time::Duration;

pub(super) const DEFAULT_CLOUDFLARE_API_BASE: &str = "https://api.cloudflare.com/client/v4";
const DNS_HTTP_TIMEOUT: Duration = Duration::from_secs(30);
const CLOUDFLARE_TXT_TTL: u32 = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DnsProvider {
    Cloudflare,
    Webhook,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Dns01Config {
    pub(super) provider: DnsProvider,
    pub(super) api_token: Option<String>,
    pub(super) zone_id: Option<String>,
    pub(super) api_base_url: Option<String>,
    pub(super) webhook_url: Option<String>,
    pub(super) propagation_wait: Duration,
}

impl fmt::Debug for Dns01Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Dns01Config")
            .field("provider", &self.provider)
            .field("api_token", &self.api_token.as_ref().map(|_| "<redacted>"))
            .field("zone_id", &self.zone_id)
            .field("api_base_url", &self.api_base_url)
            .field("webhook_url", &self.webhook_url)
            .field("propagation_wait", &self.propagation_wait)
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CloudflareRecordRef {
    pub(super) zone_id: String,
    pub(super) record_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DnsChallengeRecord {
    pub(super) domain: String,
    pub(super) fqdn: String,
    pub(super) value: String,
    pub(super) cloudflare: Option<CloudflareRecordRef>,
}

pub(super) struct Dns01Client {
    http: reqwest::Client,
    config: Dns01Config,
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

    pub(super) async fn present(
        &self,
        domain: &str,
        value: &str,
    ) -> Result<DnsChallengeRecord, String> {
        let normalized = normalize_domain(domain);
        let fqdn = challenge_fqdn(&normalized);
        let cloudflare = match self.config.provider {
            DnsProvider::Cloudflare => Some(self.cf_present(&normalized, &fqdn, value).await?),
            DnsProvider::Webhook => {
                self.webhook_call("present", &normalized, &fqdn, value)
                    .await?;
                None
            }
        };
        Ok(DnsChallengeRecord {
            domain: normalized,
            fqdn,
            value: value.to_owned(),
            cloudflare,
        })
    }

    pub(super) async fn cleanup(&self, record: &DnsChallengeRecord) -> Result<(), String> {
        match self.config.provider {
            DnsProvider::Cloudflare => {
                let Some(ref cf_ref) = record.cloudflare else {
                    return Ok(());
                };
                self.cf_cleanup(cf_ref).await
            }
            DnsProvider::Webhook => {
                self.webhook_call("cleanup", &record.domain, &record.fqdn, &record.value)
                    .await
            }
        }
    }

    pub(super) async fn cleanup_all(&self, records: &[DnsChallengeRecord]) {
        for record in records {
            if let Err(error) = self.cleanup(record).await {
                tracing::warn!(
                    target: "kxed::runtime",
                    category = "tls",
                    domain = %record.domain,
                    fqdn = %record.fqdn,
                    error = %error,
                    "ACME DNS-01 TXT cleanup failed"
                );
            }
        }
    }

    fn cf_base_url(&self) -> &str {
        self.config
            .api_base_url
            .as_deref()
            .unwrap_or(DEFAULT_CLOUDFLARE_API_BASE)
    }

    fn cf_token(&self) -> Result<&str, String> {
        self.config
            .api_token
            .as_deref()
            .filter(|t| !t.is_empty())
            .ok_or_else(|| "ACME DNS-01 Cloudflare api_token is missing".to_owned())
    }

    async fn cf_resolve_zone(&self, domain: &str) -> Result<String, String> {
        if let Some(ref zone_id) = self.config.zone_id {
            return Ok(zone_id.clone());
        }
        let base = self.cf_base_url();
        let token = self.cf_token()?;
        for zone_name in candidate_zones(domain) {
            let url = format!("{base}/zones?name={zone_name}");
            let resp = self
                .http
                .get(&url)
                .bearer_auth(token)
                .send()
                .await
                .map_err(|error| format!("Cloudflare zone lookup request failed: {error}"))?;
            let zones: Vec<CfId> = parse_cf_response(resp, "zone lookup")
                .await?
                .unwrap_or_default();
            if let Some(found) = zones.into_iter().find(|z| !z.id.is_empty()) {
                return Ok(found.id);
            }
        }
        Err(format!("Cloudflare zone not found for domain {domain}"))
    }

    async fn cf_present(
        &self,
        domain: &str,
        fqdn: &str,
        value: &str,
    ) -> Result<CloudflareRecordRef, String> {
        let zone_id = self.cf_resolve_zone(domain).await?;
        let url = format!("{}/zones/{zone_id}/dns_records", self.cf_base_url());
        let payload = CfTxtCreate {
            record_type: "TXT",
            name: fqdn,
            content: value,
            ttl: CLOUDFLARE_TXT_TTL,
        };
        let resp = self
            .http
            .post(&url)
            .bearer_auth(self.cf_token()?)
            .json(&payload)
            .send()
            .await
            .map_err(|error| format!("Cloudflare TXT create request failed: {error}"))?;
        let record_id = parse_cf_response::<CfId>(resp, "TXT create")
            .await?
            .map(|r| r.id)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| "Cloudflare TXT create response missing record id".to_owned())?;
        Ok(CloudflareRecordRef { zone_id, record_id })
    }

    async fn cf_cleanup(&self, record: &CloudflareRecordRef) -> Result<(), String> {
        let base = self.cf_base_url();
        let token = self.cf_token()?;
        let url = format!(
            "{base}/zones/{}/dns_records/{}",
            record.zone_id, record.record_id
        );
        let resp = self
            .http
            .delete(&url)
            .bearer_auth(token)
            .send()
            .await
            .map_err(|error| format!("Cloudflare TXT delete request failed: {error}"))?;
        let status = resp.status();
        if status == reqwest::StatusCode::NOT_FOUND || status.is_success() {
            return Ok(());
        }
        Err(format!(
            "Cloudflare TXT delete failed with HTTP {}",
            status.as_u16()
        ))
    }

    async fn webhook_call(
        &self,
        action: &str,
        domain: &str,
        fqdn: &str,
        value: &str,
    ) -> Result<(), String> {
        let url = self
            .config
            .webhook_url
            .as_deref()
            .ok_or_else(|| "ACME DNS-01 webhook_url is missing".to_owned())?;
        let payload = WebhookPayload {
            action,
            domain,
            fqdn,
            value,
        };
        let mut req = self.http.post(url).json(&payload);
        if let Some(token) = self.config.api_token.as_deref().filter(|t| !t.is_empty()) {
            req = req.bearer_auth(token);
        }
        let resp = req
            .send()
            .await
            .map_err(|error| format!("ACME DNS-01 webhook {action} request failed: {error}"))?;
        if !resp.status().is_success() {
            return Err(format!(
                "ACME DNS-01 webhook {action} failed with HTTP {}",
                resp.status().as_u16()
            ));
        }
        Ok(())
    }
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

fn normalize_domain(domain: &str) -> String {
    domain.trim().trim_end_matches('.').to_ascii_lowercase()
}

async fn parse_cf_response<T: serde::de::DeserializeOwned>(
    resp: reqwest::Response,
    op: &str,
) -> Result<Option<T>, String> {
    let status = resp.status();
    let body: CfResponse<T> = resp.json().await.map_err(|error| {
        format!(
            "Cloudflare {op} response invalid (HTTP {}): {error}",
            status.as_u16()
        )
    })?;
    if !status.is_success() || !body.success {
        return Err(format!(
            "Cloudflare {op} failed (HTTP {}): {}",
            status.as_u16(),
            format_cf_errors(&body.errors)
        ));
    }
    Ok(body.result)
}

fn format_cf_errors(errors: &[CfError]) -> String {
    if errors.is_empty() {
        return "unknown error".to_owned();
    }
    errors
        .iter()
        .map(|err| match (err.code, err.message.as_deref()) {
            (Some(code), Some(msg)) => format!("{code}: {msg}"),
            (None, Some(msg)) => msg.to_owned(),
            (Some(code), None) => format!("code {code}"),
            (None, None) => "unknown error".to_owned(),
        })
        .collect::<Vec<_>>()
        .join("; ")
}

#[derive(Serialize)]
struct CfTxtCreate<'a> {
    #[serde(rename = "type")]
    record_type: &'a str,
    name: &'a str,
    content: &'a str,
    ttl: u32,
}

#[derive(Deserialize)]
struct CfId {
    #[serde(default)]
    id: String,
}

#[derive(Deserialize)]
struct CfError {
    code: Option<i64>,
    message: Option<String>,
}

#[derive(Deserialize)]
struct CfResponse<T> {
    #[serde(default)]
    success: bool,
    result: Option<T>,
    #[serde(default)]
    errors: Vec<CfError>,
}

#[derive(Serialize)]
struct WebhookPayload<'a> {
    action: &'a str,
    domain: &'a str,
    fqdn: &'a str,
    value: &'a str,
}
