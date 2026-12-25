mod api;
mod delete;
mod xml;

use super::record::{
    DnsConflictPolicy, DnsRecordData, DnsRecordType, DnsTtl, normalize_name, validate_spec,
};
use super::{DnsError, DnsRecordSpec, DnsWriteOutcome};
use crate::aws_sigv4::{AwsCredentials, AwsSigner};
use std::collections::BTreeSet;
use std::time::Duration;
use xml::{AliasEntry, Change, Rrset, quote_txt, unquote_txt};

const DEFAULT_TTL: u32 = 300;
const MARKER_TTL: u32 = 300;

/// Route53 连接参数。变更默认等到 `INSYNC` 才返回。
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Route53Config {
    pub credentials: AwsCredentials,
    pub region: String,
    pub hosted_zone_id: Option<String>,
    pub api_base_url: Option<String>,
    pub wait_in_sync: bool,
    pub change_poll_interval: Duration,
    pub change_sync_timeout: Duration,
}

impl Route53Config {
    pub fn new(credentials: AwsCredentials) -> Self {
        Self {
            credentials,
            region: "us-east-1".to_owned(),
            hosted_zone_id: None,
            api_base_url: None,
            wait_in_sync: true,
            change_poll_interval: Duration::from_secs(2),
            change_sync_timeout: Duration::from_secs(300),
        }
    }

    pub fn with_region(mut self, region: impl Into<String>) -> Self {
        self.region = region.into();
        self
    }

    pub fn with_hosted_zone_id(mut self, id: impl Into<String>) -> Self {
        self.hosted_zone_id = Some(id.into());
        self
    }

    pub fn with_api_base_url(mut self, url: impl Into<String>) -> Self {
        self.api_base_url = Some(url.into());
        self
    }

    pub fn with_wait_in_sync(mut self, wait: bool) -> Self {
        self.wait_in_sync = wait;
        self
    }

    pub fn with_change_poll_interval(mut self, interval: Duration) -> Self {
        self.change_poll_interval = interval;
        self
    }
}

pub(super) struct Route53Dns {
    pub(super) http: reqwest::Client,
    pub(super) config: Route53Config,
    pub(super) signer: AwsSigner,
}

impl Route53Dns {
    pub(super) fn new(http: reqwest::Client, config: Route53Config) -> Self {
        let signer = AwsSigner::new(config.credentials.clone(), config.region.clone(), "route53");
        Self {
            http,
            config,
            signer,
        }
    }

    pub(super) async fn upsert(&self, spec: &DnsRecordSpec) -> Result<DnsWriteOutcome, DnsError> {
        let name = validate_spec(spec)?;
        if spec.proxied {
            return Err(DnsError::Unsupported("proxied is Cloudflare only".into()));
        }
        let zone = self.resolve_zone(spec.zone.as_deref(), &name).await?;
        let type_str = spec.data.record_type().as_str();
        let existing = self.list_name(&zone, &name, None).await?;
        let current = existing.iter().find(|r| r.record_type == type_str);
        let ttl = match spec.ttl {
            DnsTtl::Auto => DEFAULT_TTL,
            DnsTtl::Seconds(s) => s,
        };

        if spec.conflict == DnsConflictPolicy::Coexist {
            let mut merged: Vec<String> = current
                .map(|r| r.values.iter().map(|v| unquote_txt(v)).collect())
                .unwrap_or_default();
            let before = merged.len();
            for value in spec.data.values() {
                if !merged.contains(&value) {
                    merged.push(value);
                }
            }
            if current.is_some() && merged.len() == before {
                return Ok(DnsWriteOutcome::Unchanged);
            }
            let rrset = Rrset {
                name: name.clone(),
                record_type: type_str.to_owned(),
                ttl: Some(current.and_then(|r| r.ttl).unwrap_or(ttl)),
                values: merged.iter().map(|v| quote_txt(v)).collect(),
                alias: None,
            };
            self.change(
                &zone,
                &[Change {
                    action: "UPSERT",
                    rrset: &rrset,
                }],
            )
            .await?;
            return Ok(if current.is_some() {
                DnsWriteOutcome::Updated
            } else {
                DnsWriteOutcome::Created
            });
        }

        let exclusive = spec.data.record_type() == DnsRecordType::Cname;
        if let Some(other) = existing
            .iter()
            .find(|r| r.record_type != type_str && (exclusive || r.record_type == "CNAME"))
        {
            return Err(DnsError::Conflict(format!(
                "{name} already has a {} record that cannot coexist with {type_str}",
                other.record_type
            )));
        }
        let marker = self.read_marker(&zone, &name, type_str).await?;
        let owner = spec.owner.as_str();
        let desired = desired_rrset(&name, spec, ttl);
        match (current, marker.as_deref()) {
            (Some(_), m) if m != Some(owner) => Err(DnsError::Conflict(format!(
                "{name} {type_str} is not owned by {owner}"
            ))),
            (None, Some(m)) if m != owner => Err(DnsError::Conflict(format!(
                "{name} {type_str} is reserved by {m}"
            ))),
            (Some(cur), _) => {
                if same_rrset(cur, &desired) {
                    return Ok(DnsWriteOutcome::Unchanged);
                }
                self.change(
                    &zone,
                    &[Change {
                        action: "UPSERT",
                        rrset: &desired,
                    }],
                )
                .await?;
                Ok(DnsWriteOutcome::Updated)
            }
            (None, existing_marker) => {
                let marker_rrset = marker_rrset(&name, type_str, owner);
                let marker_action = if existing_marker.is_some() {
                    "UPSERT"
                } else {
                    "CREATE"
                };
                self.change(
                    &zone,
                    &[
                        Change {
                            action: "CREATE",
                            rrset: &desired,
                        },
                        Change {
                            action: marker_action,
                            rrset: &marker_rrset,
                        },
                    ],
                )
                .await?;
                Ok(DnsWriteOutcome::Created)
            }
        }
    }
}

fn marker_name(name: &str, type_str: &str) -> String {
    format!("_owner-{}.{name}", type_str.to_ascii_lowercase())
}

fn marker_rrset(name: &str, type_str: &str, owner: &str) -> Rrset {
    Rrset {
        name: marker_name(name, type_str),
        record_type: "TXT".to_owned(),
        ttl: Some(MARKER_TTL),
        values: vec![quote_txt(owner)],
        alias: None,
    }
}

fn desired_rrset(name: &str, spec: &DnsRecordSpec, ttl: u32) -> Rrset {
    let record_type = spec.data.record_type().as_str().to_owned();
    match &spec.data {
        DnsRecordData::Alias { alias, .. } => Rrset {
            name: name.to_owned(),
            record_type,
            ttl: None,
            values: Vec::new(),
            alias: Some(AliasEntry {
                hosted_zone_id: alias.hosted_zone_id.clone(),
                dns_name: normalize_name(&alias.target),
                evaluate_target_health: alias.evaluate_target_health,
            }),
        },
        DnsRecordData::Txt(values) => Rrset {
            name: name.to_owned(),
            record_type,
            ttl: Some(ttl),
            values: values.iter().map(|v| quote_txt(v)).collect(),
            alias: None,
        },
        data => Rrset {
            name: name.to_owned(),
            record_type,
            ttl: Some(ttl),
            values: data.values(),
            alias: None,
        },
    }
}

fn same_rrset(current: &Rrset, desired: &Rrset) -> bool {
    let normalize = |r: &Rrset| -> BTreeSet<String> {
        r.values
            .iter()
            .map(|v| {
                if r.record_type == "TXT" {
                    unquote_txt(v)
                } else {
                    normalize_name(v)
                }
            })
            .collect()
    };
    current.ttl == desired.ttl
        && current.alias == desired.alias
        && normalize(current) == normalize(desired)
}
