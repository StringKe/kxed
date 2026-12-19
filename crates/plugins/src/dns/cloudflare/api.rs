use super::super::record::{candidate_zones, normalize_name};
use super::super::DnsError;
use super::CloudflareDns;
use kxed_core::ExposeSecret;
use reqwest::{Method, StatusCode};
use serde::{Deserialize, Serialize};

pub(super) const DEFAULT_BASE_URL: &str = "https://api.cloudflare.com/client/v4";

#[derive(Debug, Clone, Deserialize)]
pub(super) struct CfRecord {
    pub(super) id: String,
    #[serde(rename = "type")]
    pub(super) record_type: String,
    #[serde(default)]
    pub(super) name: String,
    #[serde(default)]
    pub(super) content: String,
    pub(super) ttl: Option<u32>,
    pub(super) proxied: Option<bool>,
    pub(super) comment: Option<String>,
}

#[derive(Serialize)]
pub(super) struct CfWrite<'a> {
    #[serde(rename = "type")]
    pub(super) record_type: &'a str,
    pub(super) name: &'a str,
    pub(super) content: &'a str,
    pub(super) ttl: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) proxied: Option<bool>,
    pub(super) comment: &'a str,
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
struct CfEnvelope<T> {
    #[serde(default)]
    success: bool,
    result: Option<T>,
    #[serde(default)]
    errors: Vec<CfError>,
}

impl CloudflareDns {
    fn base(&self) -> &str {
        self.config
            .api_base_url
            .as_deref()
            .unwrap_or(DEFAULT_BASE_URL)
            .trim_end_matches('/')
    }

    async fn call<T: serde::de::DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<&CfWrite<'_>>,
        op: &str,
    ) -> Result<Option<T>, DnsError> {
        let mut request = self
            .http
            .request(method, format!("{}{path}", self.base()))
            .bearer_auth(self.config.api_token.expose_secret())
            .query(query);
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = request
            .send()
            .await
            .map_err(|e| DnsError::Unavailable(format!("Cloudflare {op} request failed: {e}")))?;
        let status = response.status();
        if status == StatusCode::NOT_FOUND && op == "record delete" {
            return Ok(None);
        }
        let text = response
            .text()
            .await
            .map_err(|e| DnsError::Unavailable(format!("Cloudflare {op} body read failed: {e}")))?;
        let envelope: Result<CfEnvelope<T>, _> = serde_json::from_str(&text);
        let detail = match &envelope {
            Ok(env) => format_errors(&env.errors),
            Err(_) => "unparseable response".to_owned(),
        };
        if status.is_success() {
            if let Ok(env) = envelope {
                if env.success {
                    return Ok(env.result);
                }
            }
        }
        let message = format!(
            "Cloudflare {op} failed (HTTP {}): {detail}",
            status.as_u16()
        );
        Err(match status.as_u16() {
            401 | 403 => DnsError::Denied(message),
            409 => DnsError::Conflict(message),
            429 | 500..=599 => DnsError::Unavailable(message),
            _ => DnsError::Failed(message),
        })
    }

    pub(super) async fn resolve_zone(
        &self,
        override_zone: Option<&str>,
        name: &str,
    ) -> Result<String, DnsError> {
        if let Some(zone) = override_zone.or(self.config.zone_id.as_deref()) {
            return Ok(zone.to_owned());
        }
        for candidate in candidate_zones(name) {
            let zones: Vec<CfId> = self
                .call(
                    Method::GET,
                    "/zones",
                    &[("name", &candidate)],
                    None,
                    "zone lookup",
                )
                .await?
                .unwrap_or_default();
            if let Some(zone) = zones.into_iter().find(|z| !z.id.is_empty()) {
                return Ok(zone.id);
            }
        }
        Err(DnsError::NotFound(format!(
            "Cloudflare zone not found for {name}"
        )))
    }

    pub(super) async fn list(&self, zone: &str, name: &str) -> Result<Vec<CfRecord>, DnsError> {
        let records: Vec<CfRecord> = self
            .call(
                Method::GET,
                &format!("/zones/{zone}/dns_records"),
                &[("name", name), ("per_page", "100")],
                None,
                "record list",
            )
            .await?
            .unwrap_or_default();
        Ok(records
            .into_iter()
            .filter(|r| normalize_name(&r.name) == name)
            .collect())
    }

    pub(super) async fn create(&self, zone: &str, body: &CfWrite<'_>) -> Result<String, DnsError> {
        let created: Option<CfId> = self
            .call(
                Method::POST,
                &format!("/zones/{zone}/dns_records"),
                &[],
                Some(body),
                "record create",
            )
            .await?;
        created
            .map(|r| r.id)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| DnsError::Failed("Cloudflare record create response missing id".into()))
    }

    pub(super) async fn update(
        &self,
        zone: &str,
        id: &str,
        body: &CfWrite<'_>,
    ) -> Result<(), DnsError> {
        self.call::<CfId>(
            Method::PUT,
            &format!("/zones/{zone}/dns_records/{id}"),
            &[],
            Some(body),
            "record update",
        )
        .await
        .map(|_| ())
    }

    pub(super) async fn remove(&self, zone: &str, id: &str) -> Result<(), DnsError> {
        self.call::<CfId>(
            Method::DELETE,
            &format!("/zones/{zone}/dns_records/{id}"),
            &[],
            None,
            "record delete",
        )
        .await
        .map(|_| ())
    }
}

fn format_errors(errors: &[CfError]) -> String {
    if errors.is_empty() {
        return "unknown error".to_owned();
    }
    errors
        .iter()
        .map(|e| match (e.code, e.message.as_deref()) {
            (Some(code), Some(message)) => format!("{code}: {message}"),
            (None, Some(message)) => message.to_owned(),
            (Some(code), None) => format!("code {code}"),
            (None, None) => "unknown error".to_owned(),
        })
        .collect::<Vec<_>>()
        .join("; ")
}
