use crate::sync::SyncConfig;
use crate::{SearchLimits, MAX_ANALYTICS_ROWS, MAX_LIMIT};
use kxed_core::{ConfigError, ConfigSection, ExposeSecret, SecretString};
use kxed_plugin_seaorm::sea_orm::ConnectOptions;
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

const MAX_URL_BYTES: usize = 8_192;
const MAX_CONNECTIONS: u64 = 256;
const MAX_TIMEOUT_MS: u64 = 300_000;
const MAX_TEXT_SEARCH_CONFIG_BYTES: usize = 63;

/// 外部引擎的取值只在对应 feature 启用时存在，未启用时配置反序列化失败。
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum EngineKind {
    Database,
    /// 进程内索引，只用于单进程开发与测试；N>1 时启动失败。
    Memory,
    #[cfg(feature = "elasticsearch")]
    Elasticsearch,
    #[cfg(feature = "opensearch")]
    OpenSearch,
    #[cfg(feature = "clickhouse")]
    ClickHouse,
    #[cfg(feature = "meilisearch")]
    Meilisearch,
    #[cfg(feature = "typesense")]
    Typesense,
}

#[derive(Deserialize)]
pub struct SearchConfig {
    pub engine: EngineKind,
    pub default_limit: u32,
    pub max_limit: u32,
    pub postgres_text_search_config: String,
    pub analytics: AnalyticsConfig,
    pub sync: SyncConfig,
    #[cfg(feature = "elasticsearch")]
    pub elasticsearch: crate::ClusterConfig,
    #[cfg(feature = "opensearch")]
    pub opensearch: crate::ClusterConfig,
    #[cfg(feature = "clickhouse")]
    pub clickhouse: crate::ClickHouseConfig,
    #[cfg(feature = "meilisearch")]
    pub meilisearch: crate::MeilisearchConfig,
    #[cfg(feature = "typesense")]
    pub typesense: crate::TypesenseConfig,
    #[cfg(feature = "lake")]
    pub lake: crate::LakeConfig,
}

#[derive(Deserialize)]
pub struct AnalyticsConfig {
    /// 为空时分析查询复用 SeaORM 连接；设置后指向只读副本或分析集群，建议使用只读账户。
    pub url: SecretString,
    pub max_rows: u32,
    pub max_connections: u32,
    pub acquire_timeout_ms: u64,
}

impl ConfigSection for SearchConfig {
    const NAMESPACE: &'static str = "search";

    fn defaults() -> Value {
        #[allow(unused_mut)]
        let mut defaults = base_defaults();
        #[cfg(feature = "elasticsearch")]
        {
            defaults["elasticsearch"] = crate::ClusterConfig::defaults();
        }
        #[cfg(feature = "opensearch")]
        {
            defaults["opensearch"] = crate::ClusterConfig::defaults();
        }
        #[cfg(feature = "clickhouse")]
        {
            defaults["clickhouse"] = crate::ClickHouseConfig::defaults();
        }
        #[cfg(feature = "meilisearch")]
        {
            defaults["meilisearch"] = crate::MeilisearchConfig::defaults();
        }
        #[cfg(feature = "typesense")]
        {
            defaults["typesense"] = crate::TypesenseConfig::defaults();
        }
        #[cfg(feature = "lake")]
        {
            defaults["lake"] = crate::LakeConfig::defaults();
        }
        defaults
    }

    fn validate(&self) -> Result<(), ConfigError> {
        self.validate_engines()?;
        self.validate_core()
    }
}

fn base_defaults() -> Value {
    json!({
        "engine": "database",
        "default_limit": 20,
        "max_limit": MAX_LIMIT,
        "postgres_text_search_config": "simple",
        "analytics": {
            "url": "",
            "max_rows": 10_000,
            "max_connections": 5,
            "acquire_timeout_ms": 5_000
        },
        "sync": SyncConfig::defaults()
    })
}

impl SearchConfig {
    /// 每个已编译的外部引擎段都校验；被 `engine` 选中的段还要求 `url` 非空。
    fn validate_engines(&self) -> Result<(), ConfigError> {
        #[cfg(feature = "elasticsearch")]
        self.elasticsearch.validate(
            Self::NAMESPACE,
            "elasticsearch",
            self.engine == EngineKind::Elasticsearch,
        )?;
        #[cfg(feature = "opensearch")]
        self.opensearch.validate(
            Self::NAMESPACE,
            "opensearch",
            self.engine == EngineKind::OpenSearch,
        )?;
        #[cfg(feature = "clickhouse")]
        self.clickhouse
            .validate(Self::NAMESPACE, self.engine == EngineKind::ClickHouse)?;
        #[cfg(feature = "meilisearch")]
        self.meilisearch
            .validate(Self::NAMESPACE, self.engine == EngineKind::Meilisearch)?;
        #[cfg(feature = "typesense")]
        self.typesense
            .validate(Self::NAMESPACE, self.engine == EngineKind::Typesense)?;
        #[cfg(feature = "lake")]
        self.lake.validate(Self::NAMESPACE)?;
        Ok(())
    }

    fn validate_core(&self) -> Result<(), ConfigError> {
        ConfigError::ensure_range(
            Self::NAMESPACE,
            "max_limit",
            u64::from(self.max_limit),
            1,
            u64::from(MAX_LIMIT),
        )?;
        ConfigError::ensure_range(
            Self::NAMESPACE,
            "default_limit",
            u64::from(self.default_limit),
            1,
            u64::from(self.max_limit),
        )?;
        let config = &self.postgres_text_search_config;
        if config.is_empty()
            || config.len() > MAX_TEXT_SEARCH_CONFIG_BYTES
            || !config.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"_.".contains(&byte)
            })
        {
            return Err(section_error(
                "postgres_text_search_config must be 1 to 63 bytes of [a-z0-9_.]",
            ));
        }
        ConfigError::ensure_range(
            Self::NAMESPACE,
            "analytics.max_rows",
            u64::from(self.analytics.max_rows),
            1,
            u64::from(MAX_ANALYTICS_ROWS),
        )?;
        ConfigError::ensure_range(
            Self::NAMESPACE,
            "analytics.max_connections",
            u64::from(self.analytics.max_connections),
            1,
            MAX_CONNECTIONS,
        )?;
        ConfigError::ensure_range(
            Self::NAMESPACE,
            "analytics.acquire_timeout_ms",
            self.analytics.acquire_timeout_ms,
            1,
            MAX_TIMEOUT_MS,
        )?;
        self.sync.validate(Self::NAMESPACE)?;
        let url = self.analytics.url.expose_secret();
        if url.is_empty() {
            return Ok(());
        }
        if self.engine != EngineKind::Database {
            return Err(section_error("analytics.url requires engine = database"));
        }
        let valid = url.len() <= MAX_URL_BYTES
            && url.trim() == url
            && !url.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
            && matches!(
                url.split_once(':'),
                Some(("postgres" | "postgresql" | "mysql" | "sqlite", _))
            );
        if valid {
            Ok(())
        } else {
            Err(section_error(
                "analytics.url must be a postgres, mysql or sqlite URL of at most 8192 bytes",
            ))
        }
    }
}

impl SearchConfig {
    pub fn limits(&self) -> SearchLimits {
        SearchLimits {
            default_limit: self.default_limit,
            max_limit: self.max_limit,
            max_rows: self.analytics.max_rows,
        }
    }

    /// 延迟建连：分析库在启动时不可达不阻止启动，调用时返回 `SearchError::Unavailable`。
    pub(crate) fn analytics_connect_options(&self) -> Option<ConnectOptions> {
        let url = self.analytics.url.expose_secret();
        if url.is_empty() {
            return None;
        }
        let mut options = ConnectOptions::new(url.to_owned());
        options
            .max_connections(self.analytics.max_connections)
            .min_connections(0)
            .acquire_timeout(Duration::from_millis(self.analytics.acquire_timeout_ms))
            .connect_lazy(true)
            .sqlx_logging(false);
        Some(options)
    }
}

fn section_error(message: &str) -> ConfigError {
    ConfigError::Section {
        namespace: SearchConfig::NAMESPACE,
        message: message.to_owned(),
    }
}
