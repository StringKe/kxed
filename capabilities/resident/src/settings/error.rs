use std::fmt::{self, Display, Formatter};
use std::time::Duration;

/// [`super::ResidentSettings::validate`] 返回的配置校验错误；`field` 为结构体字段名，错误消息仅输出编译期边界或关联字段名而不回显原始输入值。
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

/// [`ResidentSettingsError`] 报告的具体违反规则。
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

/// [`ResidentSettingRule::Range`] 中的数值或时长上下界。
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
