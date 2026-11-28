use super::columns::ident;
use super::{ClickHouseEngine, ClickHouseOptions, DEFAULT_MAX_BATCH_BYTES, DEFAULT_MAX_BATCH_DOCS};
use crate::search::SearchError;
use kxed_core::{ConfigError, ExposeSecret, SecretString};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

const MAX_URL_BYTES: u64 = 8_192;
const MAX_BATCH_DOCS: u64 = 100_000;
const MAX_BATCH_BYTES: u64 = 256 * 1024 * 1024;

/// `search.clickhouse` 配置段，由 `search.engine = "clickhouse"` 选用；`url` 与 `password` 是 secret。
#[derive(Deserialize)]
#[non_exhaustive]
pub struct ClickHouseConfig {
    pub url: SecretString,
    pub user: String,
    pub password: SecretString,
    pub database: String,
    pub table_prefix: String,
    #[serde(with = "kxed_duration")]
    pub timeout: Duration,
    pub max_batch_docs: u32,
    pub max_batch_bytes: u64,
    pub async_insert: bool,
}

impl ClickHouseConfig {
    pub fn defaults() -> Value {
        json!({
            "url": "",
            "user": "",
            "password": "",
            "database": "default",
            "table_prefix": "",
            "timeout": "10s",
            "max_batch_docs": DEFAULT_MAX_BATCH_DOCS,
            "max_batch_bytes": DEFAULT_MAX_BATCH_BYTES,
            "async_insert": false
        })
    }

    /// `required` 为 true 表示 ClickHouse 是当前引擎，此时 `url` 不能为空。错误不回显 URL 与密码。
    pub fn validate(&self, namespace: &'static str, required: bool) -> Result<(), ConfigError> {
        let section = |message: &str| ConfigError::Section {
            namespace,
            message: message.to_owned(),
        };
        ConfigError::ensure_duration_range(
            namespace,
            "clickhouse.timeout",
            self.timeout,
            crate::search::config::MIN_TIMEOUT,
            crate::search::config::MAX_TIMEOUT,
        )?;
        ConfigError::ensure_range(
            namespace,
            "clickhouse.max_batch_docs",
            u64::from(self.max_batch_docs),
            1,
            MAX_BATCH_DOCS,
        )?;
        ConfigError::ensure_range(
            namespace,
            "clickhouse.max_batch_bytes",
            self.max_batch_bytes,
            1_024,
            MAX_BATCH_BYTES,
        )?;
        if ident(&self.database).is_err() {
            return Err(section(
                "clickhouse.database must be an identifier of [A-Za-z0-9_]",
            ));
        }
        if !self.table_prefix.is_empty() && ident(&self.table_prefix).is_err() {
            return Err(section(
                "clickhouse.table_prefix must be empty or an identifier of [A-Za-z0-9_]",
            ));
        }
        let url = self.url.expose_secret();
        if url.is_empty() {
            return if required {
                Err(section(
                    "clickhouse.url is required when engine = clickhouse",
                ))
            } else {
                Ok(())
            };
        }
        let valid = url.len() as u64 <= MAX_URL_BYTES
            && url.trim() == url
            && !url.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
            && (url.starts_with("http://") || url.starts_with("https://"));
        if !valid {
            return Err(section(
                "clickhouse.url must be an http or https URL of at most 8192 bytes",
            ));
        }
        let url_has_user = reqwest::Url::parse(url).is_ok_and(|url| !url.username().is_empty());
        if !self.password.expose_secret().is_empty() && self.user.is_empty() && !url_has_user {
            return Err(section(
                "clickhouse.password requires clickhouse.user or user:password in the URL",
            ));
        }
        Ok(())
    }

    pub fn options(&self) -> ClickHouseOptions {
        let password = self.password.expose_secret();
        ClickHouseOptions {
            url: self.url.expose_secret().to_owned(),
            user: (!self.user.is_empty()).then(|| self.user.clone()),
            password: (!password.is_empty()).then(|| password.to_owned()),
            database: self.database.clone(),
            table_prefix: self.table_prefix.clone(),
            timeout: self.timeout,
            max_batch_docs: self.max_batch_docs,
            max_batch_bytes: self.max_batch_bytes,
            async_insert: self.async_insert,
        }
    }

    /// 只解析参数、不建连，ClickHouse 在启动时不可达不影响 readiness。
    pub fn engine(&self) -> Result<ClickHouseEngine, SearchError> {
        ClickHouseEngine::new(self.options())
    }
}
