use crate::{config_schema_error, ConfigError, ConfigSection, ExposeSecret, SecretString};
use axum::http::HeaderName;
use serde::{Deserialize, Deserializer};
use serde_json::{json, Value};
use std::collections::BTreeMap;

const SIGNATURE_HEADER: &str = "webhook-signature";
const TIMESTAMP_HEADER: &str = "webhook-timestamp";

/// `webhooks` namespace：`webhooks.<name>` 是一个来源的密钥与头名，`<name>` 是 [`super::WebhookSource::NAME`]。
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
            if source.signature_header == source.timestamp_header {
                return Err(ConfigError::section(
                    Self::NAMESPACE,
                    format!("{name}: signature_header and timestamp_header must differ"),
                ));
            }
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
    #[serde(default, deserialize_with = "optional_secret")]
    pub(super) secret: Option<SecretString>,
    #[serde(default = "signature_header", deserialize_with = "header_name")]
    pub(super) signature_header: HeaderName,
    #[serde(default = "timestamp_header", deserialize_with = "header_name")]
    pub(super) timestamp_header: HeaderName,
}

pub(super) fn signature_header() -> HeaderName {
    HeaderName::from_static(SIGNATURE_HEADER)
}

pub(super) fn timestamp_header() -> HeaderName {
    HeaderName::from_static(TIMESTAMP_HEADER)
}

/// 空字符串与不写相同，`KXED__WEBHOOKS__<NAME>__SECRET=` 不会变成一把空密钥。
fn optional_secret<'de, D>(deserializer: D) -> Result<Option<SecretString>, D::Error>
where
    D: Deserializer<'de>,
{
    let secret = Option::<SecretString>::deserialize(deserializer)?;
    Ok(secret.filter(|secret| !secret.expose_secret().is_empty()))
}

fn header_name<'de, D>(deserializer: D) -> Result<HeaderName, D::Error>
where
    D: Deserializer<'de>,
{
    let name = String::deserialize(deserializer)?;
    HeaderName::from_bytes(name.as_bytes())
        .map_err(|_| config_schema_error("must be a valid HTTP header name"))
}
