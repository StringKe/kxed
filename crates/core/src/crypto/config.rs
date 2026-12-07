use super::key::{AppKey, AppKeyRing};
use super::slug::{
    format_cookie_name, format_prefixed_name, is_valid_app_slug, slugify_app_name,
    MAX_APP_NAME_BYTES, MAX_APP_SLUG_BYTES,
};
use crate::{config_schema_error, ConfigError, ConfigSection, ExposeSecret, SecretString};
use serde::{Deserialize, Deserializer};
use serde_json::{json, Value};

/// `app` namespace：应用标识（`name`/`slug`）、主密钥、轮换前密钥与对外绝对地址。
/// 集群内每个进程必须取同一组值，否则不同节点签发的 cookie 名称或 token 无法互通。
#[derive(Deserialize)]
pub struct AppConfig {
    #[serde(default, deserialize_with = "optional_key")]
    key: Option<AppKey>,
    #[serde(default, deserialize_with = "key_list")]
    previous_keys: Vec<AppKey>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    slug: Option<String>,
}

crate::config_section!(
    AppConfig,
    cluster_consistent = ["key", "previous_keys", "url", "name", "slug"],
    secret_keys = ["key", "previous_keys"]
);

impl ConfigSection for AppConfig {
    const NAMESPACE: &'static str = "app";

    fn defaults() -> Value {
        json!({ "previous_keys": [] })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if self.key.is_none() && !self.previous_keys.is_empty() {
            return Err(ConfigError::section(
                Self::NAMESPACE,
                "previous_keys requires key: previous keys only verify, so a current key must issue",
            ));
        }
        if let Some(url) = &self.url {
            if !valid_base_url(url) {
                return Err(ConfigError::section(
                    Self::NAMESPACE,
                    "url must be an absolute http or https origin with an optional path, without query or fragment",
                ));
            }
        }
        if let Some(name) = &self.name {
            let trimmed = name.trim();
            if trimmed.is_empty() || trimmed.len() > MAX_APP_NAME_BYTES {
                return Err(ConfigError::section(
                    Self::NAMESPACE,
                    format!(
                        "name must be non-empty after trimming and at most {MAX_APP_NAME_BYTES} bytes"
                    ),
                ));
            }
        }
        if let Some(slug) = &self.slug {
            if !is_valid_app_slug(slug) {
                return Err(ConfigError::section(
                    Self::NAMESPACE,
                    format!(
                        "slug must be 1..={MAX_APP_SLUG_BYTES} bytes of [a-z0-9_] without leading or trailing underscore"
                    ),
                ));
            }
        }
        Ok(())
    }
}

impl AppConfig {
    /// 对外绝对地址，去掉结尾的 `/`；签名 URL 按它拼接，不信任请求的 Host 头。
    pub fn url(&self) -> Option<&str> {
        self.url.as_deref().map(|url| url.trim_end_matches('/'))
    }

    /// 人类可读应用名（trim 后）。
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref().map(str::trim)
    }

    /// 显式配置的机器 slug。
    pub fn slug(&self) -> Option<&str> {
        self.slug.as_deref()
    }

    /// 统一的应用级机器 slug：显式 `app.slug` 优先，其次由 `app.name` 确定性派生，均未配置时返回 `None`。
    pub fn effective_slug(&self) -> Option<String> {
        if let Some(slug) = &self.slug {
            return Some(slug.clone());
        }
        self.name()
            .filter(|name| !name.is_empty())
            .map(slugify_app_name)
    }

    /// 统一的 Cookie 前缀：复用 [`Self::effective_slug`]，均未配置时返回 `None`。
    pub fn cookie_prefix(&self) -> Option<String> {
        self.effective_slug()
    }

    /// 统一的应用级命名空间：配置了 `app.slug`/`app.name` 时返回其 slug，否则返回 `fallback`。
    pub fn namespace(&self, fallback: &str) -> String {
        self.effective_slug().unwrap_or_else(|| fallback.to_owned())
    }

    /// 拼接带分隔符的通用键/主题/分组前缀：有应用 slug 时返回 `<slug>{separator}{suffix}`，否则返回 `kxed{separator}{suffix}`。
    pub fn prefixed_key(&self, separator: &str, suffix: &str) -> String {
        format_prefixed_name(self.effective_slug().as_deref(), separator, suffix)
    }

    /// 拼接 Redis 键前缀：有应用 slug 时返回 `<slug>:{segment}`，否则返回 `kxed:{segment}`。
    pub fn redis_prefix(&self, segment: &str) -> String {
        self.prefixed_key(":", segment)
    }

    /// 按 `app.cookie_prefix()` 为逻辑 Cookie 名拼接前缀，保留 `__Host-` / `__Secure-` 在最前。
    pub fn cookie_name(&self, logical: &str) -> String {
        let prefix = self.cookie_prefix();
        format_cookie_name(prefix.as_deref(), logical)
    }

    pub fn has_key(&self) -> bool {
        self.key.is_some()
    }

    /// 只有 `app.url` 写明 `http://` 时为 false，本地/局域网明文 HTTP 开发的浏览器才收得下应用与插件写入的 Cookie；未配置或 `https://` 时恒为 true（fail-closed）。
    pub fn is_https(&self) -> bool {
        !self.url().is_some_and(|url| url.starts_with("http://"))
    }

    /// `app.key` 在前、`app.previous_keys` 按配置顺序在后；未配置 `app.key` 时为空。
    /// 其他组件从第一把派生子密钥签发，用全部派生结果验证。
    pub fn keys(&self) -> impl Iterator<Item = &AppKey> {
        self.key.iter().chain(&self.previous_keys)
    }

    /// 构造应用密钥环（当前 `app.key` 在前、`app.previous_keys` 在后）；未配置 `app.key` 时返回 `None`。
    pub fn keyring(&self) -> Option<AppKeyRing> {
        let current = self.key.clone()?;
        Some(AppKeyRing::new(current, self.previous_keys.iter().cloned()))
    }
}

fn valid_base_url(url: &str) -> bool {
    let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
    else {
        return false;
    };
    let host = rest.split('/').next().unwrap_or_default();
    !host.is_empty()
        && !rest.contains(['?', '#', '@'])
        && !rest
            .bytes()
            .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
}

static WARNED_WEAK_PREVIOUS_KEY: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn parse<E: serde::de::Error>(text: &SecretString) -> Result<AppKey, E> {
    AppKey::from_base64(text.expose_secret()).map_err(config_schema_error)
}

fn parse_previous<E: serde::de::Error>(text: &SecretString) -> Result<AppKey, E> {
    let (key, weak) =
        AppKey::from_base64_previous(text.expose_secret()).map_err(config_schema_error)?;
    if weak && !WARNED_WEAK_PREVIOUS_KEY.swap(true, std::sync::atomic::Ordering::Relaxed) {
        tracing::warn!(
            "app.previous_keys contains a legacy low-entropy or placeholder key; complete re-encryption and remove it from app.previous_keys"
        );
    }
    Ok(key)
}

fn optional_key<'de, D>(deserializer: D) -> Result<Option<AppKey>, D::Error>
where
    D: Deserializer<'de>,
{
    match Option::<SecretString>::deserialize(deserializer)? {
        Some(text) if text.expose_secret().is_empty() => Ok(None),
        Some(text) => parse(&text).map(Some),
        None => Ok(None),
    }
}

fn key_list<'de, D>(deserializer: D) -> Result<Vec<AppKey>, D::Error>
where
    D: Deserializer<'de>,
{
    Vec::<SecretString>::deserialize(deserializer)?
        .iter()
        .map(parse_previous)
        .collect()
}
