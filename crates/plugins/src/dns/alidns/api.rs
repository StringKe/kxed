use super::AliDns;
use super::acs3::{Acs3Request, acs3_sign, rfc3986};
use crate::dns::DnsError;
use kxed_core::ExposeSecret;
use kxed_utils::crypto::{random_bytes, sha256_hex};
use serde::Deserialize;
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) const DEFAULT_ENDPOINT: &str = "https://alidns.aliyuncs.com";
const API_VERSION: &str = "2015-01-09";

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct AliRecord {
    #[serde(default)]
    pub(super) record_id: String,
    #[serde(default, rename = "Type")]
    pub(super) record_type: String,
    #[serde(default)]
    pub(super) value: String,
    #[serde(default, rename = "TTL")]
    pub(super) ttl: Option<u32>,
    #[serde(default)]
    pub(super) remark: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ListResponse {
    #[serde(default)]
    domain_records: Records,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase")]
struct Records {
    #[serde(default)]
    record: Vec<AliRecord>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct AddResponse {
    #[serde(default)]
    record_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ErrorBody {
    code: Option<String>,
    message: Option<String>,
}

impl AliDns {
    async fn call(
        &self,
        action: &str,
        params: &[(&str, &str)],
    ) -> Result<serde_json::Value, DnsError> {
        let endpoint = self.config.endpoint.as_deref().unwrap_or(DEFAULT_ENDPOINT);
        let mut url = url::Url::parse(endpoint)
            .map_err(|e| DnsError::Invalid(format!("invalid AliDNS endpoint: {e}")))?;
        let host = match (url.host_str(), url.port()) {
            (Some(h), Some(p)) => format!("{h}:{p}"),
            (Some(h), None) => h.to_owned(),
            _ => return Err(DnsError::Invalid("AliDNS endpoint has no host".into())),
        };
        let date = iso_date(now_unix());
        let nonce = random_bytes(16)
            .map(const_hex::encode)
            .map_err(|_| DnsError::Unavailable("random source unavailable".into()))?;
        let content_sha256 = sha256_hex(b"");
        let token = self
            .config
            .security_token
            .as_ref()
            .map(|t| t.expose_secret().to_owned());
        let signed = acs3_sign(
            &Acs3Request {
                method: "POST",
                host: &host,
                action,
                version: API_VERSION,
                query: params,
                date: &date,
                nonce: &nonce,
                content_sha256: &content_sha256,
                security_token: token.as_deref(),
            },
            &self.config.access_key_id,
            self.config.access_key_secret.expose_secret(),
        );
        let query = params
            .iter()
            .map(|(k, v)| format!("{}={}", rfc3986(k), rfc3986(v)))
            .collect::<Vec<_>>()
            .join("&");
        url.set_query((!query.is_empty()).then_some(query.as_str()));
        let mut request = self
            .http
            .post(url)
            .header("accept", "application/json")
            .header("x-acs-action", action)
            .header("x-acs-version", API_VERSION)
            .header("x-acs-date", &date)
            .header("x-acs-signature-nonce", &nonce)
            .header("x-acs-content-sha256", &content_sha256)
            .header("authorization", signed.authorization);
        if let Some(token) = token {
            request = request.header("x-acs-security-token", token);
        }
        let response = request
            .send()
            .await
            .map_err(|e| DnsError::Unavailable(format!("AliDNS {action} request failed: {e}")))?;
        let status = response.status();
        let text = response
            .text()
            .await
            .map_err(|e| DnsError::Unavailable(format!("AliDNS {action} body read failed: {e}")))?;
        if status.is_success() {
            return serde_json::from_str(&text)
                .map_err(|e| DnsError::Failed(format!("AliDNS {action} response invalid: {e}")));
        }
        let body: ErrorBody = serde_json::from_str(&text).unwrap_or(ErrorBody {
            code: None,
            message: None,
        });
        let code = body.code.unwrap_or_default();
        let message = format!(
            "AliDNS {action} failed (HTTP {}): {code} {}",
            status.as_u16(),
            body.message.unwrap_or_default()
        );
        Err(classify(status.as_u16(), &code, message))
    }

    pub(super) async fn zone_exists(&self, domain: &str) -> Result<bool, DnsError> {
        match self
            .call("DescribeDomainInfo", &[("DomainName", domain)])
            .await
        {
            Ok(_) => Ok(true),
            Err(DnsError::NotFound(_)) => Ok(false),
            Err(other) => Err(other),
        }
    }

    pub(super) async fn list(&self, zone: &str, name: &str) -> Result<Vec<AliRecord>, DnsError> {
        let value = self
            .call(
                "DescribeSubDomainRecords",
                &[
                    ("SubDomain", name),
                    ("DomainName", zone),
                    ("PageSize", "100"),
                ],
            )
            .await?;
        let parsed: ListResponse = serde_json::from_value(value)
            .map_err(|e| DnsError::Failed(format!("AliDNS record list invalid: {e}")))?;
        Ok(parsed.domain_records.record)
    }

    pub(super) async fn add(
        &self,
        zone: &str,
        rr: &str,
        record_type: &str,
        value: &str,
        ttl: u32,
        owner: &str,
    ) -> Result<String, DnsError> {
        let ttl = ttl.to_string();
        let response = self
            .call(
                "AddDomainRecord",
                &[
                    ("DomainName", zone),
                    ("RR", rr),
                    ("Type", record_type),
                    ("Value", value),
                    ("TTL", &ttl),
                ],
            )
            .await?;
        let id = serde_json::from_value::<AddResponse>(response)
            .map(|r| r.record_id)
            .unwrap_or_default();
        if id.is_empty() {
            return Err(DnsError::Failed(
                "AliDNS AddDomainRecord response missing RecordId".into(),
            ));
        }
        if let Err(error) = self
            .call(
                "UpdateDomainRecordRemark",
                &[("RecordId", &id), ("Remark", owner)],
            )
            .await
        {
            let _ = self.remove(&id).await;
            return Err(error);
        }
        Ok(id)
    }

    pub(super) async fn update(
        &self,
        id: &str,
        rr: &str,
        record_type: &str,
        value: &str,
        ttl: u32,
    ) -> Result<(), DnsError> {
        let ttl = ttl.to_string();
        self.call(
            "UpdateDomainRecord",
            &[
                ("RecordId", id),
                ("RR", rr),
                ("Type", record_type),
                ("Value", value),
                ("TTL", &ttl),
            ],
        )
        .await
        .map(|_| ())
    }

    pub(super) async fn remove(&self, id: &str) -> Result<(), DnsError> {
        self.call("DeleteDomainRecord", &[("RecordId", id)])
            .await
            .map(|_| ())
    }
}

fn classify(status: u16, code: &str, message: String) -> DnsError {
    if code.starts_with("InvalidDomainName.NoExist") || code == "DomainRecordNotBelongToUser" {
        return DnsError::NotFound(message);
    }
    if code.contains("Duplicate") {
        return DnsError::Conflict(message);
    }
    if status == 401
        || status == 403
        || code.starts_with("Forbidden")
        || code.starts_with("InvalidAccessKey")
        || code.starts_with("SignatureDoesNotMatch")
        || code.starts_with("IncompleteSignature")
        || code.starts_with("InvalidSecurityToken")
    {
        return DnsError::Denied(message);
    }
    if status == 429
        || status >= 500
        || code.starts_with("Throttling")
        || code.starts_with("ServiceUnavailable")
    {
        return DnsError::Unavailable(message);
    }
    DnsError::Failed(message)
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn iso_date(unix_secs: i64) -> String {
    let days = unix_secs.div_euclid(86_400);
    let secs = unix_secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe as i64 + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        secs / 3_600,
        (secs % 3_600) / 60,
        secs % 60
    )
}
