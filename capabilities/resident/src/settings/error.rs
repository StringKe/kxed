use std::fmt::{self, Display, Formatter};
use std::time::Duration;

/// [`super::ResidentSettings::validate`] 的失败原因。`field` 是 `ResidentSettings` 的字段名，
/// 上层按自己的配置键改写；`rule` 里的界限都是编译期常量或其他字段名，消息不回显配置值。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("invalid Resident setting {field}: {rule}")]
pub struct ResidentSettingsError {
    pub field: &'static str,
    pub rule: ResidentSettingRule,
}

impl ResidentSettingsError {
    pub(crate) fn new(field: &'static str, rule: ResidentSettingRule) -> Self {
        Self { field, rule }
    }
}

/// 被违反的约束。引用其他字段时给出的是 `ResidentSettings` 字段名；`claim_span` 指由
/// `placement_lease_renew_interval`、`placement_lease_duration` 与 `placement_claim_grace` 推出的接管跨度。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResidentSettingRule {
    Range {
        min: ResidentSettingBound,
        max: ResidentSettingBound,
    },
    NotAbove(&'static str),
    Below(&'static str),
    NotBelow(&'static str),
    AtLeastFourTimes(&'static str),
    HandshakeSkipCoverage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResidentSettingBound {
    Count(u64),
    Duration(Duration),
}

impl Display for ResidentSettingBound {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Count(count) => write!(formatter, "{count}"),
            Self::Duration(duration) => write!(formatter, "{duration:?}"),
        }
    }
}

impl Display for ResidentSettingRule {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Range { min, max } => write!(formatter, "must be between {min} and {max}"),
            Self::NotAbove(other) => write!(formatter, "must not exceed {other}"),
            Self::Below(other) => write!(formatter, "must be below {other}"),
            Self::NotBelow(other) => write!(formatter, "must be at least {other}"),
            Self::AtLeastFourTimes(other) => write!(formatter, "must be at least 4 times {other}"),
            Self::HandshakeSkipCoverage => formatter.write_str(
                "skipping the claim handshake needs the predecessor stop (sweep reach + call_timeout + deactivate_timeout) to end before claim_span",
            ),
        }
    }
}
