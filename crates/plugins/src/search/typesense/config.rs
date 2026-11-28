use super::TypesenseEngine;
use crate::search::SearchError;
use kxed_core::{ConfigError, ExposeSecret, SecretString};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

const MAX_URL_BYTES: u64 = 8_192;

/// `search.typesense` 配置段，由 `search.engine = "typesense"` 选用；`url` 与 `api_key` 是 secret。
#[derive(Deserialize)]
#[non_exhaustive]
pub struct TypesenseConfig {
    pub url: SecretString,
    pub api_key: SecretString,
    #[serde(with = "kxed_duration")]
    pub timeout: Duration,
    pub index_prefix: String,
    pub locale: String,
}

impl TypesenseConfig {
    pub fn defaults() -> Value {
        json!({
            "url": "",
            "api_key": "",
            "timeout": "10s",
            "index_prefix": "",
            "locale": ""
        })
    }

    /// `required` 为 true 表示 Typesense 是当前引擎，此时 `url` 不能为空。错误不回显 URL 与 key。
    pub fn validate(&self, namespace: &'static str, required: bool) -> Result<(), ConfigError> {
        let section = |message: &str| ConfigError::Section {
            namespace,
            message: message.to_owned(),
        };
        ConfigError::ensure_duration_range(
            namespace,
            "typesense.timeout",
            self.timeout,
            crate::search::config::MIN_TIMEOUT,
            crate::search::config::MAX_TIMEOUT,
        )?;
        crate::search::http::index_prefix("typesense", self.index_prefix.clone())
            .map_err(|error| section(&error.to_string()))?;
        let locale_ok = self.locale.len() <= 16
            && self
                .locale
                .bytes()
                .all(|byte| byte.is_ascii_alphabetic() || byte == b'-');
        if !locale_ok {
            return Err(section(
                "typesense.locale must be at most 16 bytes of [A-Za-z-]",
            ));
        }
        let url = self.url.expose_secret();
        if url.is_empty() {
            return if required {
                Err(section("typesense.url is required when engine = typesense"))
            } else {
                Ok(())
            };
        }
        let valid = url.len() as u64 <= MAX_URL_BYTES
            && url.trim() == url
            && !url.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
            && (url.starts_with("http://") || url.starts_with("https://"));
        if valid {
            Ok(())
        } else {
            Err(section(
                "typesense.url must be an http or https URL of at most 8192 bytes",
            ))
        }
    }

    /// 只解析参数、不建连，Typesense 在启动时不可达不影响 readiness。
    pub fn engine(&self) -> Result<TypesenseEngine, SearchError> {
        TypesenseEngine::new(
            self.url.expose_secret(),
            self.api_key.expose_secret(),
            self.timeout,
        )?
        .with_index_prefix(self.index_prefix.clone())?
        .with_locale(self.locale.clone())
    }
}
