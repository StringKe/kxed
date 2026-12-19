pub mod acs3;
mod api;

use super::record::{
    candidate_zones, normalize_name, strip_txt_quotes, validate_name, validate_spec,
    DnsConflictPolicy, DnsRecordData, DnsRecordKey, DnsRecordType, DnsTtl,
};
use super::{DnsDeleteOutcome, DnsError, DnsOwner, DnsRecordSpec, DnsWriteOutcome};
use api::AliRecord;
use kxed_core::SecretString;
use std::collections::BTreeSet;
use std::fmt;

const DEFAULT_TTL: u32 = 600;

/// 阿里云 DNS 连接参数。`domain` 缺省时按记录名逐级用 `DescribeDomainInfo` 查找托管域名。
#[derive(Clone)]
#[non_exhaustive]
pub struct AliDnsConfig {
    pub access_key_id: String,
    pub access_key_secret: SecretString,
    pub security_token: Option<SecretString>,
    pub domain: Option<String>,
    pub endpoint: Option<String>,
}

impl AliDnsConfig {
    pub fn new(access_key_id: impl Into<String>, access_key_secret: impl Into<String>) -> Self {
        Self {
            access_key_id: access_key_id.into(),
            access_key_secret: SecretString::from(access_key_secret.into()),
            security_token: None,
            domain: None,
            endpoint: None,
        }
    }

    pub fn with_security_token(mut self, token: impl Into<String>) -> Self {
        self.security_token = Some(SecretString::from(token.into()));
        self
    }

    pub fn with_domain(mut self, domain: impl Into<String>) -> Self {
        self.domain = Some(domain.into());
        self
    }

    pub fn with_endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = Some(endpoint.into());
        self
    }
}

impl fmt::Debug for AliDnsConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AliDnsConfig")
            .field("access_key_id", &"<redacted>")
            .field("access_key_secret", &"<redacted>")
            .field(
                "security_token",
                &self.security_token.as_ref().map(|_| "<redacted>"),
            )
            .field("domain", &self.domain)
            .field("endpoint", &self.endpoint)
            .finish()
    }
}

pub(super) struct AliDns {
    pub(super) http: reqwest::Client,
    pub(super) config: AliDnsConfig,
}

impl AliDns {
    pub(super) fn new(http: reqwest::Client, config: AliDnsConfig) -> Self {
        Self { http, config }
    }

    async fn resolve_zone(
        &self,
        override_zone: Option<&str>,
        name: &str,
    ) -> Result<String, DnsError> {
        if let Some(zone) = override_zone.or(self.config.domain.as_deref()) {
            return Ok(normalize_name(zone));
        }
        for candidate in candidate_zones(name) {
            if self.zone_exists(&candidate).await? {
                return Ok(candidate);
            }
        }
        Err(DnsError::NotFound(format!(
            "AliDNS domain not found for {name}"
        )))
    }

    pub(super) async fn upsert(&self, spec: &DnsRecordSpec) -> Result<DnsWriteOutcome, DnsError> {
        let name = validate_spec(spec)?;
        if spec.proxied {
            return Err(DnsError::Unsupported("proxied is Cloudflare only".into()));
        }
        if matches!(spec.data, DnsRecordData::Alias { .. }) {
            return Err(DnsError::Unsupported(
                "alias records are Route53 only".into(),
            ));
        }
        let zone = self.resolve_zone(spec.zone.as_deref(), &name).await?;
        let rr = rr_of(&name, &zone)?;
        let existing = self.list(&zone, &name).await?;
        let record_type = spec.data.record_type();
        let type_str = record_type.as_str();
        let owner = spec.owner.as_str();
        let desired = spec.data.values();
        let ttl = match spec.ttl {
            DnsTtl::Auto => DEFAULT_TTL,
            DnsTtl::Seconds(s) => s,
        };
        let same: Vec<&AliRecord> = existing
            .iter()
            .filter(|r| r.record_type.eq_ignore_ascii_case(type_str))
            .collect();

        if spec.conflict == DnsConflictPolicy::Coexist {
            let present: BTreeSet<&str> = same.iter().map(|r| strip_txt_quotes(&r.value)).collect();
            let mut created = Vec::new();
            for value in desired.iter().filter(|v| !present.contains(v.as_str())) {
                match self.add(&zone, &rr, type_str, value, ttl, owner).await {
                    Ok(id) => created.push(id),
                    Err(error) => {
                        for id in &created {
                            let _ = self.remove(id).await;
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
            !r.record_type.eq_ignore_ascii_case(type_str)
                && (exclusive || r.record_type.eq_ignore_ascii_case("CNAME"))
        }) {
            return Err(DnsError::Conflict(format!(
                "{name} already has a {} record that cannot coexist with {type_str}",
                other.record_type
            )));
        }
        if same.iter().any(|r| r.remark.as_deref() != Some(owner)) {
            return Err(DnsError::Conflict(format!(
                "{name} {type_str} is not owned by {owner}"
            )));
        }

        let mut outcome = DnsWriteOutcome::Unchanged;
        let mut spare: Vec<&AliRecord> = Vec::new();
        let mut kept: BTreeSet<String> = BTreeSet::new();
        for record in &same {
            let value = normalize_value(record_type, &record.value);
            if !(desired.contains(&value) && kept.insert(value)) {
                spare.push(record);
                continue;
            }
            if record.ttl != Some(ttl) {
                self.update(&record.record_id, &rr, type_str, &record.value, ttl)
                    .await?;
                outcome = DnsWriteOutcome::Updated;
            }
        }
        for value in desired.iter().filter(|v| !kept.contains(v.as_str())) {
            if let Some(reuse) = spare.pop() {
                self.update(&reuse.record_id, &rr, type_str, value, ttl)
                    .await?;
                outcome = DnsWriteOutcome::Updated;
            } else {
                self.add(&zone, &rr, type_str, value, ttl, owner).await?;
                if outcome == DnsWriteOutcome::Unchanged {
                    outcome = DnsWriteOutcome::Created;
                }
            }
        }
        for record in spare {
            self.remove(&record.record_id).await?;
            outcome = DnsWriteOutcome::Updated;
        }
        Ok(outcome)
    }

    pub(super) async fn delete(
        &self,
        key: &DnsRecordKey,
        owner: &DnsOwner,
    ) -> Result<DnsDeleteOutcome, DnsError> {
        let name = validate_name(&key.name)?;
        let zone = self.resolve_zone(key.zone.as_deref(), &name).await?;
        let existing = self.list(&zone, &name).await?;
        let same: Vec<&AliRecord> = existing
            .iter()
            .filter(|r| r.record_type.eq_ignore_ascii_case(key.record_type.as_str()))
            .collect();
        let owned = |r: &AliRecord| r.remark.as_deref() == Some(owner.as_str());
        let targets: Vec<&AliRecord> = match &key.only_values {
            Some(values) => same
                .into_iter()
                .filter(|r| owned(r) && values.iter().any(|v| v == strip_txt_quotes(&r.value)))
                .collect(),
            None => {
                if same.iter().any(|r| !owned(r)) {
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
            self.remove(&record.record_id).await?;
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
            .map(|r| normalize_name(&r.value)))
    }
}

fn rr_of(name: &str, zone: &str) -> Result<String, DnsError> {
    if name == zone {
        return Ok("@".to_owned());
    }
    name.strip_suffix(&format!(".{zone}"))
        .map(str::to_owned)
        .ok_or_else(|| DnsError::Invalid(format!("{name} is not inside AliDNS domain {zone}")))
}

fn normalize_value(record_type: DnsRecordType, value: &str) -> String {
    match record_type {
        DnsRecordType::Txt => strip_txt_quotes(value).to_owned(),
        _ => normalize_name(value),
    }
}
