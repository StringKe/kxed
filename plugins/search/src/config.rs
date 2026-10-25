use crate::sync::SyncConfig;
use crate::{SearchLimits, MAX_ANALYTICS_ROWS, MAX_LIMIT};
use kxed_core::{ConfigError, ConfigSection, ExposeSecret, SecretString};
use kxed_plugin_seaorm::sea_orm::ConnectOptions;
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

const MAX_URL_BYTES: usize = 8_192;
const MAX_CONNECTIONS: u64 = 256;
pub(crate) const MIN_TIMEOUT: Duration = Duration::from_millis(1);
pub(crate) const MAX_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_TEXT_SEARCH_CONFIG_BYTES: usize = 63;

/// 外部引擎的取值只在对应 feature 启用时存在，未启用时配置反序列化失败。
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SearchEngineKind {
    Database,
    /// 进程内索引，只用于单进程开发与测试；N>1 时启动失败，除非 `fabric.allow_process_local` 列出 `search`。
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
#[non_exhaustive]
pub struct SearchConfig {
    pub engine: SearchEngineKind,
    pub default_limit: u32,
    pub max_limit: u32,
    pub postgres_text_search_config: String,
    pub analytics: AnalyticsConfig,
    pub sync: SyncConfig,
    #[cfg(feature = "elasticsearch")]
    #[cfg_attr(docsrs, doc(cfg(feature = "elasticsearch")))]
    pub elasticsearch: crate::ClusterConfig,
    #[cfg(feature = "opensearch")]
    #[cfg_attr(docsrs, doc(cfg(feature = "opensearch")))]
    pub opensearch: crate::ClusterConfig,
    #[cfg(feature = "clickhouse")]
    #[cfg_attr(docsrs, doc(cfg(feature = "clickhouse")))]
    pub clickhouse: crate::ClickHouseConfig,
    #[cfg(feature = "meilisearch")]
    #[cfg_attr(docsrs, doc(cfg(feature = "meilisearch")))]
    pub meilisearch: crate::MeilisearchConfig,
    #[cfg(feature = "typesense")]
    #[cfg_attr(docsrs, doc(cfg(feature = "typesense")))]
    pub typesense: crate::TypesenseConfig,
    #[cfg(feature = "lake")]
    #[cfg_attr(docsrs, doc(cfg(feature = "lake")))]
    pub lake: crate::LakeConfig,
}

#[derive(Deserialize)]
#[non_exhaustive]
pub struct AnalyticsConfig {
    /// 为空时分析查询复用 SeaORM 连接；设置后指向只读副本或分析集群，建议使用只读账户。
    pub url: SecretString,
    pub max_rows: u32,
    pub max_connections: u32,
    #[serde(with = "humantime_serde")]
    pub acquire_timeout: Duration,
    /// 分析连接上单条语句的服务端期限；客户端放弃等待后语句不再占用分析库。
    #[serde(with = "humantime_serde")]
    pub statement_timeout: Duration,
}

kxed_core::config_section!(
    SearchConfig,
    owners = [crate::SearchPlugin],
    secret_keys = [
        "analytics.url",
        "elasticsearch.url",
        "elasticsearch.password",
        "elasticsearch.api_key",
        "opensearch.url",
        "opensearch.password",
        "opensearch.api_key",
        "clickhouse.url",
        "clickhouse.password",
        "meilisearch.url",
        "meilisearch.api_key",
        "typesense.url",
        "typesense.api_key",
        "lake.url"
    ]
);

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
        self.validate_core()?;
        self.validate_sync_budget()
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
            "acquire_timeout": "5s",
            "statement_timeout": "30s"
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
            self.engine == SearchEngineKind::Elasticsearch,
        )?;
        #[cfg(feature = "opensearch")]
        self.opensearch.validate(
            Self::NAMESPACE,
            "opensearch",
            self.engine == SearchEngineKind::OpenSearch,
        )?;
        #[cfg(feature = "clickhouse")]
        self.clickhouse
            .validate(Self::NAMESPACE, self.engine == SearchEngineKind::ClickHouse)?;
        #[cfg(feature = "meilisearch")]
        self.meilisearch.validate(
            Self::NAMESPACE,
            self.engine == SearchEngineKind::Meilisearch,
        )?;
        #[cfg(feature = "typesense")]
        self.typesense
            .validate(Self::NAMESPACE, self.engine == SearchEngineKind::Typesense)?;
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
        ConfigError::ensure_duration_range(
            Self::NAMESPACE,
            "analytics.acquire_timeout",
            self.analytics.acquire_timeout,
            MIN_TIMEOUT,
            MAX_TIMEOUT,
        )?;
        ConfigError::ensure_duration_range(
            Self::NAMESPACE,
            "analytics.statement_timeout",
            self.analytics.statement_timeout,
            MIN_TIMEOUT,
            MAX_TIMEOUT,
        )?;
        self.sync.validate(Self::NAMESPACE)?;
        let url = self.analytics.url.expose_secret();
        if url.is_empty() {
            return Ok(());
        }
        if self.engine != SearchEngineKind::Database {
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

    /// 分析连接的取连接期限，同时是归还检查的期限。
    pub fn analytics_acquire_timeout(&self) -> Duration {
        self.analytics.acquire_timeout
    }

    /// 延迟建连：分析库在启动时不可达不阻止启动，调用时返回 `SearchError::Unavailable`。
    pub fn analytics_connect_options(&self) -> Option<ConnectOptions> {
        let url = self.analytics.url.expose_secret();
        if url.is_empty() {
            return None;
        }
        let acquire = self.analytics_acquire_timeout();
        let mut options = ConnectOptions::new(url.to_owned());
        options
            .max_connections(self.analytics.max_connections)
            .min_connections(0)
            .acquire_timeout(acquire)
            .connect_lazy(true)
            .sqlx_logging(false);
        // SQLx 自带的归还 ping 没有期限，被撤销的慢查询会让连接占着池名额直到语句结束或内核判死
        kxed_plugin_seaorm::bound_release(
            &mut options,
            acquire,
            Some(self.analytics.statement_timeout),
        );
        Some(options)
    }

    /// 选中引擎单次写入的最长耗时；进程内索引与业务库引擎没有独立的请求期限。
    fn engine_write_timeout(&self) -> Option<Duration> {
        match self.engine {
            SearchEngineKind::Database | SearchEngineKind::Memory => None,
            #[cfg(feature = "elasticsearch")]
            SearchEngineKind::Elasticsearch => Some(self.elasticsearch.timeout),
            #[cfg(feature = "opensearch")]
            SearchEngineKind::OpenSearch => Some(self.opensearch.timeout),
            #[cfg(feature = "clickhouse")]
            SearchEngineKind::ClickHouse => Some(self.clickhouse.timeout),
            #[cfg(feature = "meilisearch")]
            SearchEngineKind::Meilisearch => Some(self.meilisearch.write_timeout()),
            #[cfg(feature = "typesense")]
            SearchEngineKind::Typesense => Some(self.typesense.timeout),
        }
    }

    /// relay 在四分之三租约处停止提交并放弃超时的写入；一次写入的期限不短于它时每批都会被放弃。
    fn validate_sync_budget(&self) -> Result<(), ConfigError> {
        let Some(write) = self.engine_write_timeout().filter(|_| self.sync.enabled) else {
            return Ok(());
        };
        if write < self.sync.settings().round_budget() {
            return Ok(());
        }
        Err(section_error(
            "the engine write timeout must be shorter than three quarters of sync.lease_duration",
        ))
    }
}

pub(crate) fn humantime(duration: Duration) -> String {
    humantime_serde::re::humantime::format_duration(duration).to_string()
}

fn section_error(message: &str) -> ConfigError {
    ConfigError::Section {
        namespace: SearchConfig::NAMESPACE,
        message: message.to_owned(),
    }
}
