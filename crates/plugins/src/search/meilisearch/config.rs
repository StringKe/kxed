use super::MeilisearchEngine;
use crate::search::SearchError;
use kxed_core::{ConfigError, ExposeSecret, SecretString};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

const MAX_URL_BYTES: u64 = 8_192;

/// `search.meilisearch` 配置段，由 `search.engine = "meilisearch"` 选用；`url` 与 `api_key` 是 secret。
#[derive(Deserialize)]
#[non_exhaustive]
pub struct MeilisearchConfig {
    pub url: SecretString,
    pub api_key: SecretString,
    #[serde(with = "kxed_duration")]
    pub timeout: Duration,
    /// 等待一个写入或索引管理 task 完成的上限，超过后按 `Unavailable` 处理。
    #[serde(with = "kxed_duration")]
    pub task_timeout: Duration,
    pub index_prefix: String,
}

impl MeilisearchConfig {
    pub fn defaults() -> Value {
        json!({
            "url": "",
            "api_key": "",
            "timeout": "10s",
            "task_timeout": crate::search::config::duration_text(super::DEFAULT_TASK_TIMEOUT),
            "index_prefix": ""
        })
    }

    /// 单次写入的最长耗时，引擎以它为整次写入的期限，同步配置据此与租约比较。
    pub fn write_timeout(&self) -> Duration {
        self.timeout.saturating_add(self.task_timeout)
    }

    /// `required` 为 true 表示 Meilisearch 是当前引擎，此时 `url` 不能为空。错误不回显 URL 与 key。
    pub fn validate(&self, namespace: &'static str, required: bool) -> Result<(), ConfigError> {
        let section = |message: &str| ConfigError::Section {
            namespace,
            message: message.to_owned(),
        };
        for (name, value) in [
            ("meilisearch.timeout", self.timeout),
            ("meilisearch.task_timeout", self.task_timeout),
        ] {
            ConfigError::ensure_duration_range(
                namespace,
                name,
                value,
                crate::search::config::MIN_TIMEOUT,
                crate::search::config::MAX_TIMEOUT,
            )?;
        }
        crate::search::http::index_prefix("meilisearch", self.index_prefix.clone())
            .map_err(|error| section(&error.to_string()))?;
        let url = self.url.expose_secret();
        if url.is_empty() {
            return if required {
                Err(section(
                    "meilisearch.url is required when engine = meilisearch",
                ))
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
                "meilisearch.url must be an http or https URL of at most 8192 bytes",
            ))
        }
    }

    /// 只解析参数、不建连，Meilisearch 在启动时不可达不影响 readiness。
    pub fn engine(&self) -> Result<MeilisearchEngine, SearchError> {
        MeilisearchEngine::new(
            self.url.expose_secret(),
            self.api_key.expose_secret(),
            self.timeout,
        )?
        .with_task_timeout(self.task_timeout)
        .with_index_prefix(self.index_prefix.clone())
    }
}
