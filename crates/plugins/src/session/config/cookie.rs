use super::section_error;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use kxed_core::crypto::AppConfig;
use kxed_core::{ConfigError, ExposeSecret, SecretString};
use kxed_web_site::{SiteSameSite, SiteSessionCookieOverride};
use serde::Deserialize;
use tower_sessions::cookie::{Key, SameSite};
use zeroize::Zeroizing;

const MAX_COOKIE_NAME_BYTES: usize = 128;
const MAX_COOKIE_PATH_BYTES: usize = 1_024;
const MAX_COOKIE_DOMAIN_BYTES: usize = 253;
const MAX_COOKIE_KEY_BASE64_BYTES: usize = 4_096;
const MAX_PREVIOUS_KEYS: usize = 8;

/// `session.cookie` 配置：定义会话 Cookie 的名称、作用域、安全标志与签名/加密策略。
#[derive(Deserialize)]
#[non_exhaustive]
pub struct SessionCookieConfig {
    /// Cookie 名称（默认 `"id"`；使用 `__Secure-` 或 `__Host-` 前缀时强制校验配套属性）。
    pub name: String,
    /// 可选的 Cookie `Domain` 属性（不含前导或末尾点号）。
    pub domain: Option<String>,
    /// Cookie `Path` 属性（必须以 `/` 开头，默认 `"/"`）。
    pub path: String,
    /// `SameSite` 跨站发送策略（默认 `Strict`）。
    pub same_site: SameSiteConfig,
    /// 是否附加 `Secure` 属性（默认 `true`）。
    pub secure: bool,
    /// 是否附加 `HttpOnly` 属性（默认 `true`）。
    pub http_only: bool,
    /// 是否附加 CHIPS `Partitioned` 属性（默认 `false`；开启时必须同时满足 `same_site = "none"` 与 `secure = true`）。
    #[serde(default)]
    pub partitioned: bool,
    /// Cookie 值的完整性签名或对称加密保护模式。
    pub protection: CookieProtection,
}

/// 合并站点覆写后的生效 Cookie 属性集，用于校验及构建专用会话层。
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct CookieSpec {
    pub(crate) name: String,
    pub(crate) domain: Option<String>,
    pub(crate) path: String,
    pub(crate) same_site: SameSiteConfig,
    pub(crate) secure: bool,
    pub(crate) http_only: bool,
    pub(crate) partitioned: bool,
}

impl CookieSpec {
    pub(crate) fn apply_override(&self, override_cfg: &SiteSessionCookieOverride) -> Self {
        Self {
            name: override_cfg
                .name
                .clone()
                .unwrap_or_else(|| self.name.clone()),
            domain: override_cfg.domain.clone().or_else(|| self.domain.clone()),
            path: override_cfg
                .path
                .clone()
                .unwrap_or_else(|| self.path.clone()),
            same_site: override_cfg
                .same_site
                .map(SameSiteConfig::from_site)
                .unwrap_or(self.same_site),
            secure: override_cfg.secure.unwrap_or(self.secure),
            http_only: override_cfg.http_only.unwrap_or(self.http_only),
            partitioned: override_cfg.partitioned.unwrap_or(self.partitioned),
        }
    }

    pub(crate) fn validate(&self) -> Result<(), ConfigError> {
        validate_cookie_attributes(
            &self.name,
            self.domain.as_deref(),
            &self.path,
            self.same_site,
            self.secure,
            self.partitioned,
        )
    }
}

/// 会话 Cookie 的 `SameSite` 策略。
#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SameSiteConfig {
    /// 仅同站请求携带 Cookie。
    Strict,
    /// 同站请求及安全的跨站顶级导航携带 Cookie。
    Lax,
    /// 允许跨站携带 Cookie（要求 `cookie.secure = true`）。
    None,
}

/// 会话 Cookie 的防篡改签名或机密性加密模式。
/// 未显式指定 `key` 时自动从 `app.key` 派生并随 `app.previous_keys` 平滑轮换；显式指定 `key` 时通过 `previous_keys` 验证轮换前的 Cookie。
#[derive(Deserialize)]
#[serde(tag = "mode", deny_unknown_fields, rename_all = "snake_case")]
pub enum CookieProtection {
    /// 明文传输随机不透明会话 ID（默认）。
    Plaintext,
    /// 对会话 ID 附加 HMAC 签名校验。
    Signed {
        #[serde(default)]
        key: Option<SecretString>,
        #[serde(default)]
        previous_keys: Vec<SecretString>,
    },
    /// 对会话 ID 执行对称认证加密。
    Private {
        #[serde(default)]
        key: Option<SecretString>,
        #[serde(default)]
        previous_keys: Vec<SecretString>,
    },
}

impl CookieProtection {
    pub(crate) fn keys(&self) -> Option<(bool, Option<&SecretString>, &[SecretString])> {
        match self {
            Self::Plaintext => None,
            Self::Signed { key, previous_keys } => Some((false, key.as_ref(), previous_keys)),
            Self::Private { key, previous_keys } => Some((true, key.as_ref(), previous_keys)),
        }
    }
}

impl SessionCookieConfig {
    /// 计算生效的 `Secure` 标志：显式配置 `session.cookie.secure` 时严格遵从；未显式配置且存在 RFC 强制要求
    ///（`SameSite=None`、`partitioned=true`、`__Secure-`/`__Host-` 前缀）时保持 `true`；其余跟随 `app.is_https()`。
    pub(crate) fn effective_secure(&self, explicit_secure: bool, app: &AppConfig) -> bool {
        if explicit_secure {
            return self.secure;
        }
        let rfc_requires_secure = self.same_site == SameSiteConfig::None
            || self.partitioned
            || self.name.starts_with("__Secure-")
            || self.name.starts_with("__Host-");
        if rfc_requires_secure {
            true
        } else {
            app.is_https()
        }
    }

    pub(crate) fn effective_spec(
        &self,
        explicit_name: bool,
        explicit_secure: bool,
        app: &AppConfig,
    ) -> CookieSpec {
        let name = if explicit_name {
            self.name.clone()
        } else if let Some(prefix) = app.cookie_prefix() {
            format!("{prefix}_session")
        } else {
            self.name.clone()
        };
        let secure = self.effective_secure(explicit_secure, app);
        CookieSpec {
            name,
            domain: self.domain.clone(),
            path: self.path.clone(),
            same_site: self.same_site,
            secure,
            http_only: self.http_only,
            partitioned: self.partitioned,
        }
    }

    pub(super) fn validate(&self) -> Result<(), ConfigError> {
        validate_cookie_attributes(
            &self.name,
            self.domain.as_deref(),
            &self.path,
            self.same_site,
            self.secure,
            self.partitioned,
        )?;
        let Some((_, key, previous)) = self.protection.keys() else {
            return Ok(());
        };
        if key.is_none() && !previous.is_empty() {
            return Err(section_error(
                "cookie.protection.previous_keys requires cookie.protection.key; keys derived from app.key rotate with app.previous_keys",
            ));
        }
        if previous.len() > MAX_PREVIOUS_KEYS {
            return Err(section_error(
                "cookie.protection.previous_keys exceeds 8 keys",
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
}

fn validate_cookie_attributes(
    name: &str,
    domain: Option<&str>,
    path: &str,
    same_site: SameSiteConfig,
    secure: bool,
    partitioned: bool,
) -> Result<(), ConfigError> {
    if !valid_cookie_name(name) {
        return Err(section_error("cookie.name is not a valid cookie name"));
    }
    if !valid_cookie_path(path) {
        return Err(section_error("cookie.path must be an absolute cookie path"));
    }
    if domain.is_some_and(|value| !valid_domain(value)) {
        return Err(section_error("cookie.domain is not a valid cookie domain"));
    }
    if partitioned && (same_site != SameSiteConfig::None || !secure) {
        return Err(section_error(
            "cookie.partitioned=true requires SameSite=None and cookie.secure=true",
        ));
    }
    if same_site == SameSiteConfig::None && !secure {
        return Err(section_error("SameSite=None requires cookie.secure=true"));
    }
    validate_prefix(name, domain, path, secure)
}

fn validate_prefix(
    name: &str,
    domain: Option<&str>,
    path: &str,
    secure: bool,
) -> Result<(), ConfigError> {
    if name.starts_with("__Secure-") && !secure {
        return Err(section_error(
            "__Secure- cookies require cookie.secure=true",
        ));
    }
    if name.starts_with("__Host-") && (!secure || path != "/" || domain.is_some()) {
        return Err(section_error(
            "__Host- cookies require Secure, Path=/, and no Domain",
        ));
    }
    Ok(())
}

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
    pub(crate) fn from_site(same_site: SiteSameSite) -> Self {
        match same_site {
            SiteSameSite::Strict => Self::Strict,
            SiteSameSite::Lax => Self::Lax,
            SiteSameSite::None => Self::None,
        }
    }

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
