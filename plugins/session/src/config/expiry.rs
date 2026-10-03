use super::{lifetime, section_error, MAX_SESSION_LIFETIME};
use kxed_core::{ConfigError, ConfigSection};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer};
use std::time::Duration;
use time::OffsetDateTime;
use tower_sessions::Expiry;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SessionExpiry {
    OnSessionEnd,
    OnInactivity { duration: Duration },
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
    #[serde(default, with = "humantime_serde")]
    duration: Option<Duration>,
    unix_timestamp: Option<i64>,
}

// WHY: serde 的内部标签枚举把内容缓冲到 ContentDeserializer，unknown field 不会触发 serde_ignored 的
// fail-closed 回调；同时 defaults 深合并必然带入 on_inactivity 的 duration，所以这里显式判定 kind 与随附字段。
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
