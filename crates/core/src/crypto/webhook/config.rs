use super::WebhookScheme;
use crate::{ConfigError, ConfigSection, ExposeSecret, SecretString};
use serde::{Deserialize, Deserializer};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// `webhooks` namespace：`webhooks.<name>` 是一个来源的签名格式与密钥，`<name>` 是 [`super::WebhookSource::NAME`]。
#[derive(Deserialize)]
#[serde(transparent)]
pub struct WebhooksConfig {
    sources: BTreeMap<String, WebhookConfig>,
}

crate::config_section!(WebhooksConfig);

impl ConfigSection for WebhooksConfig {
    const NAMESPACE: &'static str = "webhooks";

    fn defaults() -> Value {
        json!({})
    }

    fn validate(&self) -> Result<(), ConfigError> {
        for (name, source) in &self.sources {
            source.check().map_err(|problem| {
                ConfigError::section(Self::NAMESPACE, format!("{name}: {problem}"))
            })?;
        }
        Ok(())
    }
}

impl WebhooksConfig {
    pub(super) fn source(&self, name: &str) -> Option<&WebhookConfig> {
        self.sources.get(name)
    }
}

#[derive(Deserialize)]
pub(super) struct WebhookConfig {
    /// 可选；格式由 [`super::WebhookSource::SCHEME`] 声明，写了就要与它相同，配置校验据此提前检查密钥。
    #[serde(default)]
    pub(super) scheme: Option<WebhookScheme>,
    #[serde(default, deserialize_with = "optional_secret")]
    secret: Option<SecretString>,
    #[serde(default, deserialize_with = "secret_list")]
    previous_secrets: Vec<SecretString>,
}

impl WebhookConfig {
    /// `secret` 在前、`previous_secrets` 按配置顺序在后；没写 `secret` 时为空，有一把按 `scheme` 解不开时为 `None`。
    pub(super) fn keys(&self, scheme: WebhookScheme) -> Option<Vec<Box<[u8]>>> {
        self.secret
            .iter()
            .chain(&self.previous_secrets)
            .map(|secret| scheme.key(secret.expose_secret()))
            .collect()
    }

    /// 第三方签名格式的密钥只能来自对方，`app.key` 派生只服务同一应用内的 `kxed` 格式。
    fn check(&self) -> Result<(), String> {
        if self.secret.is_none() {
            if let Some(scheme) = self.scheme.filter(|scheme| *scheme != WebhookScheme::Kxed) {
                return Err(format!(
                    "scheme `{scheme}` requires secret: only the kxed scheme derives its key from app.key"
                ));
            }
            if !self.previous_secrets.is_empty() {
                return Err("previous_secrets requires secret: previous secrets only verify, so a current secret must sign".to_owned());
            }
        }
        match self.scheme {
            Some(scheme) if self.keys(scheme).is_none() => Err(format!(
                "secret and previous_secrets must be base64 after the optional `whsec_` prefix for scheme `{scheme}`"
            )),
            _ => Ok(()),
        }
    }
}

/// 空字符串与不写相同，`KXED__WEBHOOKS__<NAME>__SECRET=` 不会变成一把空密钥。
fn optional_secret<'de, D>(deserializer: D) -> Result<Option<SecretString>, D::Error>
where
    D: Deserializer<'de>,
{
    let secret = Option::<SecretString>::deserialize(deserializer)?;
    Ok(secret.filter(|secret| !secret.expose_secret().is_empty()))
}

fn secret_list<'de, D>(deserializer: D) -> Result<Vec<SecretString>, D::Error>
where
    D: Deserializer<'de>,
{
    let secrets = Vec::<SecretString>::deserialize(deserializer)?;
    Ok(secrets
        .into_iter()
        .filter(|secret| !secret.expose_secret().is_empty())
        .collect())
}
