use super::section_error;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use kxed_core::{ConfigError, ExposeSecret, SecretString};
use serde::Deserialize;
use tower_sessions::cookie::{Key, SameSite};
use zeroize::Zeroizing;

const MAX_COOKIE_NAME_BYTES: usize = 128;
const MAX_COOKIE_PATH_BYTES: usize = 1_024;
const MAX_COOKIE_DOMAIN_BYTES: usize = 253;
const MAX_COOKIE_KEY_BASE64_BYTES: usize = 4_096;
const MAX_PREVIOUS_KEYS: usize = 8;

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

/// `key_base64` 不写时从 `app.key` 派生并随 `app.previous_keys` 轮换；写了就只用它，
/// 这时轮换前的旧 key 写进 `previous_keys_base64`，只用于验证。
#[derive(Deserialize)]
#[serde(tag = "mode", deny_unknown_fields, rename_all = "snake_case")]
pub enum CookieProtection {
    Plaintext,
    Signed {
        #[serde(default)]
        key_base64: Option<SecretString>,
        #[serde(default)]
        previous_keys_base64: Vec<SecretString>,
    },
    Private {
        #[serde(default)]
        key_base64: Option<SecretString>,
        #[serde(default)]
        previous_keys_base64: Vec<SecretString>,
    },
}

impl CookieProtection {
    /// 明文模式返回 `None`；其余返回是否加密、显式 key 与显式旧 key。
    pub(crate) fn keys(&self) -> Option<(bool, Option<&SecretString>, &[SecretString])> {
        match self {
            Self::Plaintext => None,
            Self::Signed {
                key_base64,
                previous_keys_base64,
            } => Some((false, key_base64.as_ref(), previous_keys_base64)),
            Self::Private {
                key_base64,
                previous_keys_base64,
            } => Some((true, key_base64.as_ref(), previous_keys_base64)),
        }
    }
}

impl SessionCookieConfig {
    pub(super) fn validate(&self) -> Result<(), ConfigError> {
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
        let Some((_, key, previous)) = self.protection.keys() else {
            return Ok(());
        };
        if key.is_none() && !previous.is_empty() {
            return Err(section_error(
                "cookie.protection.previous_keys_base64 requires cookie.protection.key_base64; keys derived from app.key rotate with app.previous_keys",
            ));
        }
        if previous.len() > MAX_PREVIOUS_KEYS {
            return Err(section_error(
                "cookie.protection.previous_keys_base64 exceeds 8 keys",
            ));
        }
        for secret in key.into_iter().chain(previous) {
            let value = secret.expose_secret();
            if value.is_empty()
                || value.len() > MAX_COOKIE_KEY_BASE64_BYTES
                || value.bytes().any(|byte| byte.is_ascii_whitespace())
            {
                return Err(section_error(
                    "cookie protection key is empty, exceeds 4096 bytes, or contains whitespace",
                ));
            }
            decode_key(secret)?;
        }
        Ok(())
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

/// section 校验与安装 cookie layer 共用：密钥不合格时预检与启动给出同一条错误。
pub(crate) fn decode_key(secret: &SecretString) -> Result<Key, ConfigError> {
    let bytes = STANDARD
        .decode(secret.expose_secret())
        .map(Zeroizing::new)
        .map_err(|_| key_error())?;
    Key::try_from(bytes.as_slice()).map_err(|_| key_error())
}

fn key_error() -> ConfigError {
    section_error("session cookie protection key must be valid base64 for at least 64 bytes")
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
