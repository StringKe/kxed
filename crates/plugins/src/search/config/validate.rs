use super::{
    SearchConfig, SearchEngineKind, MAX_CONNECTIONS, MAX_TEXT_SEARCH_CONFIG_BYTES, MAX_TIMEOUT,
    MAX_URL_BYTES, MIN_TIMEOUT,
};
use crate::search::MAX_LIMIT;
use kxed_core::{ConfigError, ConfigSection, ExposeSecret};
use std::time::Duration;

const MAX_ANALYTICS_ROWS: u32 = 100_000;

impl SearchConfig {
    /// 校验每个已编译的外部引擎配置段；被 `engine` 选中的段同时要求 `url` 非空。
    pub(super) fn validate_engines(&self) -> Result<(), ConfigError> {
        #[cfg(feature = "search-elasticsearch")]
        self.elasticsearch.validate(
            Self::NAMESPACE,
            "elasticsearch",
            self.engine == SearchEngineKind::Elasticsearch,
        )?;
        #[cfg(feature = "search-opensearch")]
        self.opensearch.validate(
            Self::NAMESPACE,
            "opensearch",
            self.engine == SearchEngineKind::OpenSearch,
        )?;
        #[cfg(feature = "analytics-clickhouse")]
        self.clickhouse
            .validate(Self::NAMESPACE, self.engine == SearchEngineKind::ClickHouse)?;
        #[cfg(feature = "search-meilisearch")]
        self.meilisearch.validate(
            Self::NAMESPACE,
            self.engine == SearchEngineKind::Meilisearch,
        )?;
        #[cfg(feature = "search-typesense")]
        self.typesense
            .validate(Self::NAMESPACE, self.engine == SearchEngineKind::Typesense)?;
        #[cfg(feature = "analytics-lake")]
        self.lake.validate(Self::NAMESPACE)?;
        Ok(())
    }

    pub(super) fn validate_core(&self) -> Result<(), ConfigError> {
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

    fn engine_write_timeout(&self) -> Option<Duration> {
        match self.engine {
            SearchEngineKind::Database | SearchEngineKind::Memory => None,
            #[cfg(feature = "search-elasticsearch")]
            SearchEngineKind::Elasticsearch => Some(self.elasticsearch.timeout),
            #[cfg(feature = "search-opensearch")]
            SearchEngineKind::OpenSearch => Some(self.opensearch.timeout),
            #[cfg(feature = "analytics-clickhouse")]
            SearchEngineKind::ClickHouse => Some(self.clickhouse.timeout),
            #[cfg(feature = "search-meilisearch")]
            SearchEngineKind::Meilisearch => Some(self.meilisearch.write_timeout()),
            #[cfg(feature = "search-typesense")]
            SearchEngineKind::Typesense => Some(self.typesense.timeout),
        }
    }

    /// relay 在四分之三租约处截止提交并放弃超时写入；单次写入超时须短于该预算。
    pub(super) fn validate_sync_budget(&self) -> Result<(), ConfigError> {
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

fn section_error(message: &str) -> ConfigError {
    ConfigError::Section {
        namespace: SearchConfig::NAMESPACE,
        message: message.to_owned(),
    }
}
