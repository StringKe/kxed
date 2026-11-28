use super::{ClusterAuth, ElasticsearchOptions, Refresh};
use kxed_core::{ConfigError, ExposeSecret, SecretString};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

const MAX_URL_BYTES: usize = 8_192;
const MAX_BATCH_DOCS: u64 = 100_000;
const MAX_BATCH_BYTES: u64 = 256 * 1024 * 1024;

/// `search.elasticsearch` 与 `search.opensearch` 配置段；`url`、`password` 与 `api_key` 是 secret。
#[derive(Deserialize)]
#[non_exhaustive]
pub struct ClusterConfig {
    pub url: SecretString,
    pub user: String,
    pub password: SecretString,
    /// Elasticsearch API key 的 base64 值；设置后优先于 user 与 password。
    pub api_key: SecretString,
    pub index_prefix: String,
    pub analyzer: String,
    /// 为空时检索使用 `analyzer`。
    pub search_analyzer: String,
    pub refresh: RefreshSetting,
    #[serde(with = "kxed_duration")]
    pub timeout: Duration,
    pub max_batch_docs: u32,
    pub max_batch_bytes: u64,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RefreshSetting {
    None,
    WaitFor,
    Immediate,
}

impl ClusterConfig {
    pub fn defaults() -> Value {
        json!({
            "url": "",
            "user": "",
            "password": "",
            "api_key": "",
            "index_prefix": "",
            "analyzer": "standard",
            "search_analyzer": "",
            "refresh": "none",
            "timeout": "10s",
            "max_batch_docs": 1_000,
            "max_batch_bytes": 10 * 1024 * 1024
        })
    }

    /// `section` 是配置段名（elasticsearch 或 opensearch）；`required` 表示它是当前引擎，此时 `url` 不能为空。
    pub fn validate(
        &self,
        namespace: &'static str,
        section: &'static str,
        required: bool,
    ) -> Result<(), ConfigError> {
        let error = |message: String| ConfigError::Section { namespace, message };
        ConfigError::ensure_duration_range(
            namespace,
            &format!("{section}.timeout"),
            self.timeout,
            crate::search::config::MIN_TIMEOUT,
            crate::search::config::MAX_TIMEOUT,
        )?;
        ConfigError::ensure_range(
            namespace,
            &format!("{section}.max_batch_docs"),
            u64::from(self.max_batch_docs),
            1,
            MAX_BATCH_DOCS,
        )?;
        ConfigError::ensure_range(
            namespace,
            &format!("{section}.max_batch_bytes"),
            self.max_batch_bytes,
            1_024,
            MAX_BATCH_BYTES,
        )?;
        self.options()
            .validate(section)
            .map_err(|invalid| error(invalid.to_string()))?;
        let url = self.url.expose_secret();
        if url.is_empty() {
            return if required {
                Err(error(format!(
                    "{section}.url is required when engine = {section}"
                )))
            } else {
                Ok(())
            };
        }
        let valid = url.len() <= MAX_URL_BYTES
            && url.trim() == url
            && !url.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
            && (url.starts_with("http://") || url.starts_with("https://"));
        if !valid {
            return Err(error(format!(
                "{section}.url must be an http or https URL of at most 8192 bytes"
            )));
        }
        let url_has_user = reqwest::Url::parse(url).is_ok_and(|url| !url.username().is_empty());
        let unused_password = !self.password.expose_secret().is_empty()
            && self.user.is_empty()
            && self.api_key.expose_secret().is_empty()
            && !url_has_user;
        if unused_password {
            return Err(error(format!(
                "{section}.password requires {section}.user or user:password in the URL"
            )));
        }
        Ok(())
    }

    pub fn options(&self) -> ElasticsearchOptions {
        let mut options = ElasticsearchOptions::new()
            .with_index_prefix(self.index_prefix.clone())
            .with_analyzer(self.analyzer.clone())
            .with_refresh(match self.refresh {
                RefreshSetting::None => Refresh::None,
                RefreshSetting::WaitFor => Refresh::WaitFor,
                RefreshSetting::Immediate => Refresh::Immediate,
            })
            .with_timeout(self.timeout)
            .with_max_batch(self.max_batch_docs, self.max_batch_bytes);
        if !self.search_analyzer.is_empty() {
            options = options.with_search_analyzer(self.search_analyzer.clone());
        }
        let api_key = self.api_key.expose_secret();
        if !api_key.is_empty() {
            options = options.with_auth(ClusterAuth::ApiKey(api_key.to_owned()));
        } else if !self.user.is_empty() {
            let password = self.password.expose_secret().to_owned();
            options = options.with_auth(ClusterAuth::Basic {
                user: self.user.clone(),
                password,
            });
        }
        options
    }

    pub fn url(&self) -> &str {
        self.url.expose_secret()
    }
}
