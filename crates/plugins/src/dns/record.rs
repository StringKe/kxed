use super::DnsError;
use std::net::{Ipv4Addr, Ipv6Addr};

/// 本模块管理的记录类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DnsRecordType {
    A,
    Aaaa,
    Cname,
    Txt,
}

impl DnsRecordType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::Aaaa => "AAAA",
            Self::Cname => "CNAME",
            Self::Txt => "TXT",
        }
    }
}

/// TTL：`Auto` 取服务商默认（Cloudflare 自动即 1，Route53 为 300，阿里云为 600）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DnsTtl {
    Auto,
    Seconds(u32),
}

/// Route53 别名目标，如指向 CloudFront 分发。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DnsAlias {
    pub target: String,
    pub hosted_zone_id: String,
    pub evaluate_target_health: bool,
}

/// 一组记录值。A、AAAA 与 TXT 可带多个值，CNAME 只有一个目标。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DnsRecordData {
    A(Vec<Ipv4Addr>),
    Aaaa(Vec<Ipv6Addr>),
    Cname(String),
    Txt(Vec<String>),
    /// Route53 别名记录，`record_type` 只能是 `A` 或 `Aaaa`。
    Alias {
        record_type: DnsRecordType,
        alias: DnsAlias,
    },
}

impl DnsRecordData {
    pub fn record_type(&self) -> DnsRecordType {
        match self {
            Self::A(_) => DnsRecordType::A,
            Self::Aaaa(_) => DnsRecordType::Aaaa,
            Self::Cname(_) => DnsRecordType::Cname,
            Self::Txt(_) => DnsRecordType::Txt,
            Self::Alias { record_type, .. } => *record_type,
        }
    }

    pub(super) fn values(&self) -> Vec<String> {
        match self {
            Self::A(v) => v.iter().map(ToString::to_string).collect(),
            Self::Aaaa(v) => v.iter().map(ToString::to_string).collect(),
            Self::Cname(target) => vec![normalize_name(target)],
            Self::Txt(v) => v.clone(),
            Self::Alias { .. } => Vec::new(),
        }
    }
}

/// 写入冲突策略。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DnsConflictPolicy {
    /// 默认：把同名同类型记录集整体视为 owner 的，他人记录返回 `Conflict`。
    #[default]
    Reject,
    /// 仅 TXT：与他人的值共存，只增删自己传入的值（ACME DNS-01 质询用）。
    Coexist,
}

/// owner 标记，调用方决定内容，如 `gw-websites:<部署号>`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DnsOwner(String);

impl DnsOwner {
    pub fn new(marker: impl Into<String>) -> Result<Self, DnsError> {
        let marker = marker.into();
        if marker.is_empty() || marker.len() > 100 {
            return Err(DnsError::Invalid(
                "owner marker must be 1..=100 bytes".into(),
            ));
        }
        if !marker.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(DnsError::Invalid(
                "owner marker must be printable ASCII without spaces".into(),
            ));
        }
        Ok(Self(marker))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 一次写入请求。
#[derive(Clone, Debug)]
pub struct DnsRecordSpec {
    pub name: String,
    pub data: DnsRecordData,
    pub owner: DnsOwner,
    pub ttl: DnsTtl,
    pub proxied: bool,
    pub zone: Option<String>,
    pub conflict: DnsConflictPolicy,
}

impl DnsRecordSpec {
    pub fn new(name: impl Into<String>, data: DnsRecordData, owner: DnsOwner) -> Self {
        Self {
            name: name.into(),
            data,
            owner,
            ttl: DnsTtl::Auto,
            proxied: false,
            zone: None,
            conflict: DnsConflictPolicy::Reject,
        }
    }

    pub fn with_ttl(mut self, ttl: DnsTtl) -> Self {
        self.ttl = ttl;
        self
    }

    /// 仅 Cloudflare 的 A、AAAA、CNAME：经 Cloudflare 代理，TTL 固定为自动。
    pub fn with_proxied(mut self, proxied: bool) -> Self {
        self.proxied = proxied;
        self
    }

    /// 覆盖客户端默认托管区（Cloudflare zone id、Route53 hosted zone id、阿里云域名）。
    pub fn in_zone(mut self, zone: impl Into<String>) -> Self {
        self.zone = Some(zone.into());
        self
    }

    pub fn with_conflict(mut self, conflict: DnsConflictPolicy) -> Self {
        self.conflict = conflict;
        self
    }
}

/// 删除目标。`only_values` 非空时只删这些值，其余值保留。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DnsRecordKey {
    pub name: String,
    pub record_type: DnsRecordType,
    pub zone: Option<String>,
    pub only_values: Option<Vec<String>>,
}

impl DnsRecordKey {
    pub fn new(name: impl Into<String>, record_type: DnsRecordType) -> Self {
        Self {
            name: name.into(),
            record_type,
            zone: None,
            only_values: None,
        }
    }

    pub fn in_zone(mut self, zone: impl Into<String>) -> Self {
        self.zone = Some(zone.into());
        self
    }

    pub fn only_values(mut self, values: Vec<String>) -> Self {
        self.only_values = Some(values);
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DnsWriteOutcome {
    Created,
    Updated,
    Unchanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DnsDeleteOutcome {
    Deleted,
    Absent,
}

pub(super) fn normalize_name(name: &str) -> String {
    name.trim().trim_end_matches('.').to_ascii_lowercase()
}

pub(super) fn validate_name(name: &str) -> Result<String, DnsError> {
    let normalized = normalize_name(name);
    let valid = !normalized.is_empty()
        && normalized.len() <= 253
        && normalized.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'*'))
        });
    if valid {
        Ok(normalized)
    } else {
        Err(DnsError::Invalid(format!("invalid record name {name:?}")))
    }
}

pub(super) fn strip_txt_quotes(value: &str) -> &str {
    value
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .unwrap_or(value)
}

pub(super) fn candidate_zones(name: &str) -> Vec<String> {
    let labels: Vec<&str> = name.trim_start_matches("*.").split('.').collect();
    if labels.len() < 2 {
        return Vec::new();
    }
    (0..labels.len() - 1)
        .map(|i| labels[i..].join("."))
        .collect()
}

/// 校验规格并返回规范化后的记录名。
pub(super) fn validate_spec(spec: &DnsRecordSpec) -> Result<String, DnsError> {
    let name = validate_name(&spec.name)?;
    match &spec.data {
        DnsRecordData::A(v) if v.is_empty() => {
            return Err(DnsError::Invalid(
                "A record needs at least one address".into(),
            ));
        }
        DnsRecordData::Aaaa(v) if v.is_empty() => {
            return Err(DnsError::Invalid(
                "AAAA record needs at least one address".into(),
            ));
        }
        DnsRecordData::Txt(v) if v.is_empty() || v.iter().any(String::is_empty) => {
            return Err(DnsError::Invalid(
                "TXT record needs non-empty values".into(),
            ));
        }
        DnsRecordData::Cname(target) => {
            validate_name(target)?;
        }
        DnsRecordData::Alias { record_type, alias } => {
            if !matches!(record_type, DnsRecordType::A | DnsRecordType::Aaaa) {
                return Err(DnsError::Invalid(
                    "alias record_type must be A or AAAA".into(),
                ));
            }
            validate_name(&alias.target)?;
            if alias.hosted_zone_id.trim().is_empty() {
                return Err(DnsError::Invalid("alias hosted_zone_id is empty".into()));
            }
        }
        _ => {}
    }
    if let DnsTtl::Seconds(0) = spec.ttl {
        return Err(DnsError::Invalid("ttl must be positive".into()));
    }
    if spec.conflict == DnsConflictPolicy::Coexist && spec.data.record_type() != DnsRecordType::Txt
    {
        return Err(DnsError::Invalid(
            "Coexist applies to TXT records only".into(),
        ));
    }
    Ok(name)
}
