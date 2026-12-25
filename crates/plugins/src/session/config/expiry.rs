use super::{MAX_SESSION_LIFETIME, lifetime, section_error};
use kxed_core::{ConfigError, ConfigSection};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer};
use std::time::Duration;
use time::OffsetDateTime;
use tower_sessions_core::Expiry;

/// `session.expiry` 会话默认过期策略。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SessionExpiry {
    /// 浏览器会话结束时失效（不下发 `Max-Age`）。
    OnSessionEnd,
    /// 按闲置时长 `duration` 过期（默认 `24h`）。
    OnInactivity { duration: Duration },
    /// 在指定的 Unix 秒时间戳 `unix_timestamp` 固定过期（不超过未来 1 年）。
    AtUnixTimestamp { unix_timestamp: i64 },
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum ExpiryKind {
    OnSessionEnd,
    OnInactivity,
    AtUnixTimestamp,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpiryFields {
    kind: ExpiryKind,
    #[serde(default, with = "kxed_duration")]
    duration: Option<Duration>,
    unix_timestamp: Option<i64>,
}

// 显式结构体反序列化配合 deny_unknown_fields，确保未知字段被 serde_ignored 拦截，并兼容默认配置的深层合并。
impl<'de> Deserialize<'de> for SessionExpiry {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let fields = ExpiryFields::deserialize(deserializer)?;
        if fields.unix_timestamp.is_some() && fields.kind != ExpiryKind::AtUnixTimestamp {
            return Err(kxed_core::config_schema_error(
                "session.expiry.unix_timestamp requires expiry.kind = at_unix_timestamp",
            ));
        }
        match fields.kind {
            ExpiryKind::OnSessionEnd => Ok(Self::OnSessionEnd),
            ExpiryKind::OnInactivity => Ok(Self::OnInactivity {
                duration: fields
                    .duration
                    .ok_or_else(|| D::Error::missing_field("duration"))?,
            }),
            ExpiryKind::AtUnixTimestamp => Ok(Self::AtUnixTimestamp {
                unix_timestamp: fields
                    .unix_timestamp
                    .ok_or_else(|| D::Error::missing_field("unix_timestamp"))?,
            }),
        }
    }
}

impl SessionExpiry {
    pub(super) fn validate(&self) -> Result<(), ConfigError> {
        let now = OffsetDateTime::now_utc();
        match *self {
            Self::OnSessionEnd => Ok(()),
            Self::OnInactivity { duration } => ConfigError::ensure_duration_range(
                super::SessionConfig::NAMESPACE,
                "expiry.duration",
                duration,
                Duration::from_secs(1),
                MAX_SESSION_LIFETIME,
            ),
            Self::AtUnixTimestamp { unix_timestamp } => {
                match OffsetDateTime::from_unix_timestamp(unix_timestamp) {
                    Ok(expiry)
                        if expiry > now && expiry - now <= lifetime(MAX_SESSION_LIFETIME) =>
                    {
                        Ok(())
                    }
                    Ok(_) => Err(section_error(
                        "expiry.unix_timestamp must be within the next year",
                    )),
                    Err(_) => Err(section_error(
                        "expiry.unix_timestamp is outside the supported range",
                    )),
                }
            }
        }
    }

    pub(crate) fn into_tower(self) -> Result<Expiry, ConfigError> {
        match self {
            Self::OnSessionEnd => Ok(Expiry::OnSessionEnd),
            Self::OnInactivity { duration } => Ok(Expiry::OnInactivity(lifetime(duration))),
            Self::AtUnixTimestamp { unix_timestamp } => {
                OffsetDateTime::from_unix_timestamp(unix_timestamp)
                    .map(Expiry::AtDateTime)
                    .map_err(|_| {
                        section_error("expiry.unix_timestamp is outside the supported range")
                    })
            }
        }
    }
}
