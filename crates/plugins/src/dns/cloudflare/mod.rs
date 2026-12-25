mod api;

use super::record::{
    DnsConflictPolicy, DnsRecordKey, DnsRecordType, DnsTtl, strip_txt_quotes, validate_name,
    validate_spec,
};
use super::{DnsDeleteOutcome, DnsError, DnsRecordSpec, DnsWriteOutcome};
use api::{CfRecord, CfWrite};
use kxed_core::SecretString;
use std::collections::BTreeSet;
use std::fmt;

const TXT_COEXIST_DEFAULT_TTL: u32 = 120;

/// Cloudflare 连接参数。`zone_id` 缺省时按记录名逐级查找托管区。
#[derive(Clone)]
#[non_exhaustive]
pub struct CloudflareConfig {
    pub api_token: SecretString,
    pub zone_id: Option<String>,
    pub api_base_url: Option<String>,
}

impl CloudflareConfig {
    pub fn new(api_token: impl Into<String>) -> Self {
        Self {
            api_token: SecretString::from(api_token.into()),
            zone_id: None,
            api_base_url: None,
        }
    }

    pub fn with_zone_id(mut self, zone_id: impl Into<String>) -> Self {
        self.zone_id = Some(zone_id.into());
        self
    }

    pub fn with_api_base_url(mut self, url: impl Into<String>) -> Self {
        self.api_base_url = Some(url.into());
        self
    }
}

impl fmt::Debug for CloudflareConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CloudflareConfig")
            .field("api_token", &"<redacted>")
            .field("zone_id", &self.zone_id)
            .field("api_base_url", &self.api_base_url)
            .finish()
    }
}

pub(super) struct CloudflareDns {
    pub(super) http: reqwest::Client,
    pub(super) config: CloudflareConfig,
}

impl CloudflareDns {
    pub(super) fn new(http: reqwest::Client, config: CloudflareConfig) -> Self {
        Self { http, config }
    }

    pub(super) async fn upsert(&self, spec: &DnsRecordSpec) -> Result<DnsWriteOutcome, DnsError> {
        let name = validate_spec(spec)?;
        if spec.data.record_type() == DnsRecordType::Txt && spec.proxied {
            return Err(DnsError::Invalid("TXT records cannot be proxied".into()));
        }
        if matches!(spec.data, super::DnsRecordData::Alias { .. }) {
            return Err(DnsError::Unsupported(
                "alias records are Route53 only".into(),
            ));
        }
        let zone = self.resolve_zone(spec.zone.as_deref(), &name).await?;
        let existing = self.list(&zone, &name).await?;
        let record_type = spec.data.record_type();
        let owner = spec.owner.as_str();
        let desired = spec.data.values();
        let (ttl, proxied) = match (spec.ttl, spec.proxied) {
            (_, true) => (1, Some(true)),
            (DnsTtl::Auto, false) if spec.conflict == DnsConflictPolicy::Coexist => {
                (TXT_COEXIST_DEFAULT_TTL, None)
            }
            (DnsTtl::Auto, false) => (1, proxy_flag(record_type, false)),
            (DnsTtl::Seconds(s), false) => (s, proxy_flag(record_type, false)),
        };
        let same: Vec<&CfRecord> = existing
            .iter()
            .filter(|r| r.record_type.eq_ignore_ascii_case(record_type.as_str()))
            .collect();

        if spec.conflict == DnsConflictPolicy::Coexist {
            let present: BTreeSet<&str> =
                same.iter().map(|r| strip_txt_quotes(&r.content)).collect();
            let mut created = Vec::new();
            for value in desired.iter().filter(|v| !present.contains(v.as_str())) {
                let body = write_body(record_type, &name, value, ttl, proxied, owner);
                match self.create(&zone, &body).await {
                    Ok(id) => created.push(id),
                    Err(error) => {
                        for id in &created {
                            let _ = self.remove(&zone, id).await;
                        }
                        return Err(error);
                    }
                }
            }
            return Ok(if created.is_empty() {
                DnsWriteOutcome::Unchanged
            } else {
                DnsWriteOutcome::Created
            });
        }

        let exclusive = record_type == DnsRecordType::Cname;
        if let Some(other) = existing.iter().find(|r| {
            let same_type = r.record_type.eq_ignore_ascii_case(record_type.as_str());
            !same_type && (exclusive || r.record_type.eq_ignore_ascii_case("CNAME"))
        }) {
            return Err(DnsError::Conflict(format!(
                "{name} already has a {} record that cannot coexist with {}",
                other.record_type,
                record_type.as_str()
            )));
        }
        if same.iter().any(|r| r.comment.as_deref() != Some(owner)) {
            return Err(DnsError::Conflict(format!(
                "{name} {} is not owned by {owner}",
                record_type.as_str()
            )));
        }

        let mut outcome = DnsWriteOutcome::Unchanged;
        let mut spare: Vec<&CfRecord> = Vec::new();
        let mut kept: BTreeSet<&str> = BTreeSet::new();
        for record in &same {
            let content = strip_txt_quotes(&record.content);
            let wanted = desired.iter().any(|v| v == content) && kept.insert(content);
            if !wanted {
                spare.push(record);
                continue;
            }
            if record.ttl != Some(ttl)
                || record.proxied.unwrap_or(false) != proxied.unwrap_or(false)
            {
                let body = write_body(record_type, &name, content, ttl, proxied, owner);
                self.update(&zone, &record.id, &body).await?;
                outcome = DnsWriteOutcome::Updated;
            }
        }
        for value in desired.iter().filter(|v| !kept.contains(v.as_str())) {
            let body = write_body(record_type, &name, value, ttl, proxied, owner);
            if let Some(reuse) = spare.pop() {
                self.update(&zone, &reuse.id, &body).await?;
                outcome = DnsWriteOutcome::Updated;
            } else {
                self.create(&zone, &body).await?;
                if outcome == DnsWriteOutcome::Unchanged {
                    outcome = DnsWriteOutcome::Created;
                }
            }
        }
        for record in spare {
            self.remove(&zone, &record.id).await?;
            outcome = DnsWriteOutcome::Updated;
        }
        Ok(outcome)
    }

    pub(super) async fn delete(
        &self,
        key: &DnsRecordKey,
        owner: &super::DnsOwner,
    ) -> Result<DnsDeleteOutcome, DnsError> {
        let name = validate_name(&key.name)?;
        let zone = self.resolve_zone(key.zone.as_deref(), &name).await?;
        let existing = self.list(&zone, &name).await?;
        let same: Vec<&CfRecord> = existing
            .iter()
            .filter(|r| r.record_type.eq_ignore_ascii_case(key.record_type.as_str()))
            .collect();
        let targets: Vec<&CfRecord> = match &key.only_values {
            Some(values) => same
                .iter()
                .copied()
                .filter(|r| {
                    r.comment.as_deref() == Some(owner.as_str())
                        && values.iter().any(|v| v == strip_txt_quotes(&r.content))
                })
                .collect(),
            None => {
                if same
                    .iter()
                    .any(|r| r.comment.as_deref() != Some(owner.as_str()))
                {
                    return Err(DnsError::Conflict(format!(
                        "{name} {} is not owned by {}",
                        key.record_type.as_str(),
                        owner.as_str()
                    )));
                }
                same
            }
        };
        if targets.is_empty() {
            return Ok(DnsDeleteOutcome::Absent);
        }
        for record in targets {
            self.remove(&zone, &record.id).await?;
        }
        Ok(DnsDeleteOutcome::Deleted)
    }

    pub(super) async fn find_cname(
        &self,
        name: &str,
        zone: Option<&str>,
    ) -> Result<Option<String>, DnsError> {
        let name = validate_name(name)?;
        let zone = self.resolve_zone(zone, &name).await?;
        Ok(self
            .list(&zone, &name)
            .await?
            .into_iter()
            .find(|r| r.record_type.eq_ignore_ascii_case("CNAME"))
            .map(|r| super::record::normalize_name(&r.content)))
    }
}

fn proxy_flag(record_type: DnsRecordType, proxied: bool) -> Option<bool> {
    (record_type != DnsRecordType::Txt).then_some(proxied)
}

fn write_body<'a>(
    record_type: DnsRecordType,
    name: &'a str,
    content: &'a str,
    ttl: u32,
    proxied: Option<bool>,
    owner: &'a str,
) -> CfWrite<'a> {
    CfWrite {
        record_type: record_type.as_str(),
        name,
        content,
        ttl,
        proxied,
        comment: owner,
    }
}
