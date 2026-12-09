mod validate;

use crate::seaorm::sea_orm::ConnectOptions;
use crate::search::sync::SyncConfig;
use crate::search::{SearchLimits, MAX_LIMIT};
use kxed_core::{ConfigError, ConfigSection, ExposeSecret, SecretString};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

pub(super) const MAX_URL_BYTES: usize = 8_192;
pub(super) const MAX_CONNECTIONS: u64 = 256;
pub(crate) const MIN_TIMEOUT: Duration = Duration::from_millis(1);
pub(crate) const MAX_TIMEOUT: Duration = Duration::from_secs(300);
pub(super) const MAX_TEXT_SEARCH_CONFIG_BYTES: usize = 63;

/// 搜索引擎后端类别；外部引擎变体仅在启用对应 feature 时可反序列化。
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SearchEngineKind {
    #[serde(alias = "sql")]
    Database,
    /// 进程内内存索引，适用于单进程开发与测试；集群模式下需显式登记 `fabric.allow_process_local`。
    Memory,
    #[cfg(feature = "search-elasticsearch")]
    Elasticsearch,
    #[cfg(feature = "search-opensearch")]
    OpenSearch,
    #[cfg(feature = "analytics-clickhouse")]
    ClickHouse,
    #[cfg(feature = "search-meilisearch")]
    Meilisearch,
    #[cfg(feature = "search-typesense")]
    Typesense,
}

/// 检索、分析与 outbox 同步配置段（`search.*`）。
#[derive(Deserialize)]
#[non_exhaustive]
pub struct SearchConfig {
    pub engine: SearchEngineKind,
    pub default_limit: u32,
    pub max_limit: u32,
    pub postgres_text_search_config: String,
    pub analytics: AnalyticsConfig,
    pub sync: SyncConfig,
    #[cfg(feature = "search-elasticsearch")]
    #[cfg_attr(docsrs, doc(cfg(feature = "search-elasticsearch")))]
    pub elasticsearch: crate::search::ClusterConfig,
    #[cfg(feature = "search-opensearch")]
    #[cfg_attr(docsrs, doc(cfg(feature = "search-opensearch")))]
    pub opensearch: crate::search::ClusterConfig,
    #[cfg(feature = "analytics-clickhouse")]
    #[cfg_attr(docsrs, doc(cfg(feature = "analytics-clickhouse")))]
    pub clickhouse: crate::analytics::ClickHouseConfig,
    #[cfg(feature = "search-meilisearch")]
    #[cfg_attr(docsrs, doc(cfg(feature = "search-meilisearch")))]
    pub meilisearch: crate::search::MeilisearchConfig,
    #[cfg(feature = "search-typesense")]
    #[cfg_attr(docsrs, doc(cfg(feature = "search-typesense")))]
    pub typesense: crate::search::TypesenseConfig,
    #[cfg(feature = "analytics-lake")]
    #[cfg_attr(docsrs, doc(cfg(feature = "analytics-lake")))]
    pub lake: crate::analytics::LakeConfig,
}

/// 数据库分析查询独立连接池配置（`search.analytics.*`）。
#[derive(Deserialize)]
#[non_exhaustive]
pub struct AnalyticsConfig {
    /// 为空时分析查询复用 SeaORM 主连接；配置后连接独立只读副本或分析库。
    pub url: SecretString,
    pub max_rows: u32,
    pub max_connections: u32,
    #[serde(with = "kxed_duration")]
    pub acquire_timeout: Duration,
    /// 分析连接上单条语句的服务端执行上限。
    #[serde(with = "kxed_duration")]
    pub statement_timeout: Duration,
}

kxed_core::config_section!(
    SearchConfig,
    owners = [crate::search::SearchPlugin],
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
        #[cfg(feature = "search-elasticsearch")]
        {
            defaults["elasticsearch"] = crate::search::ClusterConfig::defaults();
        }
        #[cfg(feature = "search-opensearch")]
        {
            defaults["opensearch"] = crate::search::ClusterConfig::defaults();
        }
        #[cfg(feature = "analytics-clickhouse")]
        {
            defaults["clickhouse"] = crate::analytics::ClickHouseConfig::defaults();
        }
        #[cfg(feature = "search-meilisearch")]
        {
            defaults["meilisearch"] = crate::search::MeilisearchConfig::defaults();
        }
        #[cfg(feature = "search-typesense")]
        {
            defaults["typesense"] = crate::search::TypesenseConfig::defaults();
        }
        #[cfg(feature = "analytics-lake")]
        {
            defaults["lake"] = crate::analytics::LakeConfig::defaults();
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
    pub fn limits(&self) -> SearchLimits {
        SearchLimits {
            default_limit: self.default_limit,
            max_limit: self.max_limit,
            max_rows: self.analytics.max_rows,
        }
    }

    /// 分析连接池借出连接与归还检查的超时上限。
    pub fn analytics_acquire_timeout(&self) -> Duration {
        self.analytics.acquire_timeout
    }

    /// 构造延迟建连的分析库连接池参数；分析库不可达时调用阶段返回 `SearchError::Unavailable`。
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
        crate::seaorm::bound_release(
            &mut options,
            acquire,
            Some(self.analytics.statement_timeout),
        );
        Some(options)
    }
}

pub(crate) fn duration_text(duration: Duration) -> String {
    kxed_duration::format_duration(duration).to_string()
}

#[cfg(test)]
mod tests {
    use super::{SearchConfig, SearchEngineKind};
    use kxed_core::ConfigLoader;

    #[test]
    fn engine_accepts_sql_alias_for_database() {
        for value in ["database", "sql"] {
            let loaded = ConfigLoader::testing()
                .with_override("search.engine", value)
                .unwrap()
                .load()
                .unwrap()
                .config::<SearchConfig>()
                .unwrap();
            assert_eq!(loaded.engine, SearchEngineKind::Database, "value={value}");
        }
    }
}
