use super::WebhookScheme;
use crate::{ConfigError, ConfigSection, ExposeSecret, SecretString};
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// `webhooks` namespace：`webhooks.<name>` 是一个来源的密钥，`<name>` 是 [`super::WebhookSource::NAME`]。
#[derive(Deserialize)]
#[serde(transparent)]
pub struct WebhooksConfig {
    sources: BTreeMap<String, WebhookConfig>,
}

crate::config_section!(
    WebhooksConfig,
    secret_keys = ["*.secret", "*.previous_secrets"]
);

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
    /// 配置里写了的来源名，按字典序。
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.sources.keys().map(String::as_str)
    }

    pub(super) fn source(&self, name: &str) -> Option<&WebhookConfig> {
        self.sources.get(name)
    }
}

/// 签名格式只由 [`super::WebhookSource::SCHEME`] 声明；按格式检查密钥的预检由 `App::webhook::<S>()` 登记。
#[derive(Deserialize)]
pub(super) struct WebhookConfig {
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

    fn check(&self) -> Result<(), String> {
        if self.secret.is_none() && !self.previous_secrets.is_empty() {
            return Err("previous_secrets requires secret: previous secrets only verify, so a current secret must sign".to_owned());
        }
        Ok(())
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

#[cfg(test)]
mod tests {
    use crate::{SectionCheck, section_checks};

    #[test]
    fn webhooks_config_registers_wildcard_secret_keys() {
        let check = section_checks()
            .into_iter()
            .find(|check| check.namespace == "webhooks")
            .expect("webhooks section check registered");
        for source in std::iter::once("stripe".to_owned()).chain((1..=32).map(|n| "a".repeat(n))) {
            for (field, expected) in [
                ("secret", true),
                ("previous_secrets", true),
                ("endpoint", false),
                ("secret_label", false),
            ] {
                let path = format!("{source}.{field}");
                let registered = check
                    .secret_keys
                    .iter()
                    .any(|key| SectionCheck::matches_key(key, &path));
                assert_eq!(registered, expected, "{path}");
            }
        }
        assert_eq!(check.secret_keys, ["*.secret", "*.previous_secrets"]);
    }
}
