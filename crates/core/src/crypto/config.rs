use super::key::{AppKey, Keyring};
use crate::{config_schema_error, ConfigError, ConfigSection, ExposeSecret, SecretString};
use serde::{Deserialize, Deserializer};
use serde_json::{json, Value};

/// `app` namespace：应用主密钥、只用于验证的轮换前密钥与对外绝对地址。
/// 集群内每个进程必须取同一组值，否则一个进程签发的 token 另一个进程验不过。
#[derive(Deserialize)]
pub struct AppConfig {
    #[serde(default, deserialize_with = "optional_key")]
    key: Option<AppKey>,
    #[serde(default, deserialize_with = "key_list")]
    previous_keys: Vec<AppKey>,
    #[serde(default)]
    url: Option<String>,
}

crate::config_section!(
    AppConfig,
    cluster_consistent = ["key", "previous_keys", "url"],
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
        match &self.url {
            Some(url) if !valid_base_url(url) => Err(ConfigError::section(
                Self::NAMESPACE,
                "url must be an absolute http or https origin with an optional path, without query or fragment",
            )),
            _ => Ok(()),
        }
    }
}

impl AppConfig {
    /// 对外绝对地址，去掉结尾的 `/`；签名 URL 按它拼接，不信任请求的 Host 头。
    pub fn url(&self) -> Option<&str> {
        self.url.as_deref().map(|url| url.trim_end_matches('/'))
    }

    pub fn has_key(&self) -> bool {
        self.key.is_some()
    }

    /// 只有 `app.url` 写明 `http://` 时为 false，本地 http 开发的浏览器才收得下应用写的 cookie；与维护放行 cookie 同一口径。
    pub(super) fn serves_https(&self) -> bool {
        !self.url().is_some_and(|url| url.starts_with("http://"))
    }

    /// `app.key` 在前、`app.previous_keys` 按配置顺序在后；未配置 `app.key` 时为空。
    /// 其他组件从第一把派生子密钥签发，用全部派生结果验证。
    pub fn keys(&self) -> impl Iterator<Item = &AppKey> {
        self.key.iter().chain(&self.previous_keys)
    }

    pub(super) fn keyring(&self) -> Option<Keyring> {
        let current = self.key.clone()?;
        Some(Keyring::new(current, self.previous_keys.iter().cloned()))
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

fn parse<E: serde::de::Error>(text: &SecretString) -> Result<AppKey, E> {
    AppKey::from_base64(text.expose_secret()).map_err(config_schema_error)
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
        .map(parse)
        .collect()
}
