use kxed_core::{ConfigError, ConfigSection, SecretString};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer};
use serde_json::{json, Value};
use time::OffsetDateTime;
use tower_sessions::cookie::SameSite;
use tower_sessions::Expiry;

const MAX_COOKIE_NAME_BYTES: usize = 128;
const MAX_COOKIE_PATH_BYTES: usize = 1_024;
const MAX_COOKIE_DOMAIN_BYTES: usize = 253;
const MAX_COOKIE_KEY_BASE64_BYTES: usize = 4_096;
const MAX_SESSION_LIFETIME_SECS: u64 = 31_536_000;
const MAX_SESSION_RECORD_BYTES: usize = 1_048_576;
#[cfg(feature = "memory-store")]
const MAX_MEMORY_PAYLOAD_BYTES: u64 = 268_435_456;

#[derive(Deserialize)]
pub struct SessionConfig {
    pub cookie: SessionCookieConfig,
    pub expiry: SessionExpiry,
    pub max_record_bytes: usize,
    pub memory: SessionMemoryConfig,
    pub always_save: bool,
    pub allow_process_local_in_cluster: bool,
}

#[derive(Clone, Copy, Deserialize)]
pub struct SessionMemoryConfig {
    pub max_capacity: u64,
}

#[derive(Deserialize)]
pub struct SessionCookieConfig {
    pub name: String,
    pub domain: Option<String>,
    pub path: String,
    pub same_site: SameSiteConfig,
    pub secure: bool,
    pub http_only: bool,
    pub protection: CookieProtection,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SameSiteConfig {
    Strict,
    Lax,
    None,
}

#[derive(Deserialize)]
#[serde(tag = "mode", deny_unknown_fields, rename_all = "snake_case")]
pub enum CookieProtection {
    Plaintext,
    Signed { key_base64: SecretString },
    Private { key_base64: SecretString },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SessionExpiry {
    OnSessionEnd,
    OnInactivity { seconds: u64 },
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
    seconds: Option<u64>,
    unix_timestamp: Option<i64>,
}

// WHY: serde 的内部标签枚举把内容缓冲到 ContentDeserializer，unknown field 不会触发 serde_ignored 的
// fail-closed 回调；同时 defaults 深合并必然带入 on_inactivity 的 seconds，所以这里显式判定 kind 与随附字段。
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
                seconds: fields
                    .seconds
                    .ok_or_else(|| D::Error::missing_field("seconds"))?,
            }),
            ExpiryKind::AtUnixTimestamp => Ok(Self::AtUnixTimestamp {
                unix_timestamp: fields
                    .unix_timestamp
                    .ok_or_else(|| D::Error::missing_field("unix_timestamp"))?,
            }),
        }
    }
}

impl ConfigSection for SessionConfig {
    const NAMESPACE: &'static str = "session";

    fn defaults() -> Value {
        json!({
            "cookie": {
                "name": "id",
                "domain": null,
                "path": "/",
                "same_site": "strict",
                "secure": true,
                "http_only": true,
                "protection": { "mode": "plaintext" }
            },
            "expiry": { "kind": "on_inactivity", "seconds": 86_400 },
            "max_record_bytes": 16_384,
            "memory": { "max_capacity": 16_384 },
            "always_save": false,
            "allow_process_local_in_cluster": false
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        self.cookie.validate()?;
        self.expiry.validate()?;
        if !(1..=1_000_000).contains(&self.memory.max_capacity) {
            return Err(section_error(
                "memory.max_capacity must be between 1 and 1000000",
            ));
        }
        if !(256..=MAX_SESSION_RECORD_BYTES).contains(&self.max_record_bytes) {
            return Err(section_error(
                "max_record_bytes must be between 256 and 1048576",
            ));
        }
        Ok(())
    }
}

impl SessionConfig {
    #[cfg(feature = "memory-store")]
    pub(crate) fn validate_memory_budget(&self) -> Result<(), ConfigError> {
        let payload_budget = self
            .memory
            .max_capacity
            .checked_mul(self.max_record_bytes as u64)
            .ok_or_else(|| section_error("memory session payload budget overflows"))?;
        if payload_budget > MAX_MEMORY_PAYLOAD_BYTES {
            return Err(section_error(
                "memory.max_capacity and session.max_record_bytes exceed the 256 MiB payload budget",
            ));
        }
        Ok(())
    }
}

impl SessionCookieConfig {
    fn validate(&self) -> Result<(), ConfigError> {
        if !valid_cookie_name(&self.name) {
            return Err(section_error("cookie.name is not a valid cookie name"));
        }
        if !valid_cookie_path(&self.path) {
            return Err(section_error("cookie.path must be an absolute cookie path"));
        }
        if self
            .domain
            .as_deref()
            .is_some_and(|value| !valid_domain(value))
        {
            return Err(section_error("cookie.domain is not a valid cookie domain"));
        }
        if self.same_site == SameSiteConfig::None && !self.secure {
            return Err(section_error("SameSite=None requires cookie.secure=true"));
        }
        self.validate_prefix()?;
        match &self.protection {
            CookieProtection::Plaintext => Ok(()),
            CookieProtection::Signed { key_base64 } | CookieProtection::Private { key_base64 } => {
                use kxed_core::ExposeSecret;
                let value = key_base64.expose_secret();
                if value.is_empty()
                    || value.len() > MAX_COOKIE_KEY_BASE64_BYTES
                    || value.bytes().any(|byte| byte.is_ascii_whitespace())
                {
                    Err(section_error(
                        "cookie protection key is empty, exceeds 4096 bytes, or contains whitespace",
                    ))
                } else {
                    Ok(())
                }
            }
        }
    }

    fn validate_prefix(&self) -> Result<(), ConfigError> {
        if self.name.starts_with("__Secure-") && !self.secure {
            return Err(section_error(
                "__Secure- cookies require cookie.secure=true",
            ));
        }
        if self.name.starts_with("__Host-")
            && (!self.secure || self.path != "/" || self.domain.is_some())
        {
            return Err(section_error(
                "__Host- cookies require Secure, Path=/, and no Domain",
            ));
        }
        Ok(())
    }
}

impl SameSiteConfig {
    pub(crate) fn into_tower(self) -> SameSite {
        match self {
            Self::Strict => SameSite::Strict,
            Self::Lax => SameSite::Lax,
            Self::None => SameSite::None,
        }
    }
}

impl SessionExpiry {
    fn validate(&self) -> Result<(), ConfigError> {
        let now = OffsetDateTime::now_utc();
        match *self {
            Self::OnSessionEnd => Ok(()),
            Self::OnInactivity { seconds }
                if seconds == 0 || seconds > MAX_SESSION_LIFETIME_SECS =>
            {
                Err(section_error(
                    "expiry.seconds must be between 1 and 31536000",
                ))
            }
            Self::OnInactivity { .. } => Ok(()),
            Self::AtUnixTimestamp { unix_timestamp } => {
                match OffsetDateTime::from_unix_timestamp(unix_timestamp) {
                    Ok(expiry)
                        if expiry > now
                            && expiry - now
                                <= time::Duration::seconds(MAX_SESSION_LIFETIME_SECS as i64) =>
                    {
                        Ok(())
                    }
                    Ok(_) => Err(section_error(
                        "expiry.unix_timestamp must be within the next 31536000 seconds",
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
            Self::OnInactivity { seconds } => Ok(Expiry::OnInactivity(time::Duration::seconds(
                i64::try_from(seconds)
                    .map_err(|_| section_error("expiry.seconds exceeds i64::MAX"))?,
            ))),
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

fn valid_cookie_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_COOKIE_NAME_BYTES
        && value
            .bytes()
            .all(|byte| byte > 0x20 && byte < 0x7f && !b"()<>@,;:\\\"/[]?={}".contains(&byte))
}

fn valid_cookie_path(value: &str) -> bool {
    value.starts_with('/')
        && value.len() <= MAX_COOKIE_PATH_BYTES
        && !value
            .bytes()
            .any(|byte| byte < 0x20 || byte == 0x7f || byte == b';')
}

fn valid_domain(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_COOKIE_DOMAIN_BYTES
        && !value.starts_with('.')
        && !value.ends_with('.')
        && value.split('.').all(valid_domain_label)
}

fn valid_domain_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 63
        && label
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && label
            .as_bytes()
            .last()
            .is_some_and(u8::is_ascii_alphanumeric)
        && label
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn section_error(message: impl Into<String>) -> ConfigError {
    ConfigError::Section {
        namespace: SessionConfig::NAMESPACE,
        message: message.into(),
    }
}
