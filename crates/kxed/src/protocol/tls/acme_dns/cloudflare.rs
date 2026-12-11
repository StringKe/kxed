use super::{candidate_zones, CloudflareRecordRef, Dns01Client, DEFAULT_CLOUDFLARE_API_BASE};
use serde::{Deserialize, Serialize};

const CLOUDFLARE_TXT_TTL: u32 = 120;

impl Dns01Client {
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

    pub(super) async fn cf_present_group(
        &self,
        domain: &str,
        fqdn: &str,
        values: &[String],
    ) -> Result<Vec<CloudflareRecordRef>, String> {
        let zone_id = self.cf_resolve_zone(domain).await?;
        let mut created = Vec::with_capacity(values.len());
        for value in values {
            match self.cf_create_txt(&zone_id, fqdn, value).await {
                Ok(record) => created.push(record),
                Err(error) => {
                    let _ = self.cf_cleanup_group(&created).await;
                    return Err(error);
                }
            }
        }
        Ok(created)
    }

    async fn cf_create_txt(
        &self,
        zone_id: &str,
        fqdn: &str,
        value: &str,
    ) -> Result<CloudflareRecordRef, String> {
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
        Ok(CloudflareRecordRef {
            zone_id: zone_id.to_owned(),
            record_id,
        })
    }

    pub(super) async fn cf_cleanup_group(
        &self,
        records: &[CloudflareRecordRef],
    ) -> Result<(), String> {
        let mut first_err: Option<String> = None;
        for record in records {
            if let Err(error) = self.cf_cleanup_one(record).await {
                if first_err.is_none() {
                    first_err = Some(error);
                }
            }
        }
        match first_err {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }

    async fn cf_cleanup_one(&self, record: &CloudflareRecordRef) -> Result<(), String> {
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
