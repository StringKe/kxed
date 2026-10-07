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
        match &self.protection {
            CookieProtection::Plaintext => Ok(()),
            CookieProtection::Signed { key_base64 } | CookieProtection::Private { key_base64 } => {
                let value = key_base64.expose_secret();
                if value.is_empty()
                    || value.len() > MAX_COOKIE_KEY_BASE64_BYTES
                    || value.bytes().any(|byte| byte.is_ascii_whitespace())
                {
                    Err(section_error(
                        "cookie protection key is empty, exceeds 4096 bytes, or contains whitespace",
                    ))
                } else {
                    decode_key(key_base64).map(drop)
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
