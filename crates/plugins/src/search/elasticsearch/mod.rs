//! Elasticsearch 8.x/9.x 与 OpenSearch 2.x/3.x 的 REST 实现。两者的索引、检索、bulk、聚合与别名接口一致，只有原生 SQL 的端点与回包不同，由 `Flavor` 区分。

#[cfg(feature = "analytics")]
mod aggregate;
mod alias;
mod bulk;
mod config;
mod mapping;
#[cfg(feature = "search-opensearch")]
mod opensearch;
mod options;
mod query;
#[cfg(feature = "analytics")]
mod rows;
#[cfg(feature = "analytics")]
mod sql;
#[cfg(feature = "analytics")]
mod sql_opensearch;

pub use config::{ClusterConfig, RefreshSetting};
#[cfg(feature = "search-opensearch")]
pub use opensearch::OpenSearchEngine;
pub use options::{ClusterAuth, ElasticsearchOptions, OpenSearchOptions, Refresh};

use crate::search::http::{HttpClient, Reply};
use crate::search::{EngineCapabilities, SearchError};
use options::name_byte;
use reqwest::Method;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{PoisonError, RwLock};

const MAX_INDEX_BYTES: usize = 255;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    not(all(feature = "search-elasticsearch", feature = "search-opensearch")),
    allow(dead_code)
)]
pub(crate) enum Flavor {
    Elasticsearch,
    OpenSearch,
}

/// 本进程对一个物理索引的认知。确认之后 bulk 回 `index_not_found_exception` 的记为 `Deleted`，只有集群的 `action.auto_create_index` 排除 `index_prefix` 时才会出现；否则集群按动态 mapping 自动重建它。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Presence {
    Confirmed,
    Deleted,
}

/// 两个公开引擎共用的实现。未记为 `Confirmed` 的索引写入前先探测，据此拒绝未 `ensure_index` 的索引。
pub(crate) struct Cluster {
    http: HttpClient,
    flavor: Flavor,
    options: ElasticsearchOptions,
    known: RwLock<HashMap<String, Presence>>,
}

impl Cluster {
    pub(crate) fn new(
        flavor: Flavor,
        url: &str,
        options: ElasticsearchOptions,
    ) -> Result<Self, SearchError> {
        let engine = match flavor {
            Flavor::Elasticsearch => "elasticsearch",
            Flavor::OpenSearch => "opensearch",
        };
        options.validate(engine)?;
        let http = HttpClient::new(engine, url, options.http_auth(), options.timeout)?;
        Ok(Self {
            http,
            flavor,
            options,
            known: RwLock::new(HashMap::new()),
        })
    }

    /// CountDistinct 用 cardinality 聚合，基数超过 40000 时是近似值。
    pub(crate) fn capabilities(&self) -> EngineCapabilities {
        EngineCapabilities {
            relevance: true,
            full_text: true,
            filters: true,
            external_versions: true,
            raw_sql: true,
            max_batch_docs: self.options.max_batch_docs,
            max_batch_bytes: self.options.max_batch_bytes,
        }
    }

    /// 逻辑索引名加前缀后按集群的索引命名规则校验。
    pub(crate) fn physical(&self, index: &str) -> Result<String, SearchError> {
        let name = format!("{}{index}", self.options.index_prefix);
        let valid = !index.is_empty()
            && name.len() <= MAX_INDEX_BYTES
            && name.bytes().all(name_byte)
            && !name.starts_with(['-', '_', '+', '.']);
        if valid {
            Ok(name)
        } else {
            Err(SearchError::invalid(format!(
                "index name {index} must be lowercase [a-z0-9_.-] and at most {MAX_INDEX_BYTES} bytes with the prefix"
            )))
        }
    }

    fn logical(&self, physical: &str) -> String {
        physical
            .strip_prefix(&self.options.index_prefix)
            .unwrap_or(physical)
            .to_owned()
    }

    fn mark(&self, physical: &str, presence: Presence) {
        let mut known = self.known.write().unwrap_or_else(PoisonError::into_inner);
        known.insert(physical.to_owned(), presence);
    }

    fn remember(&self, physical: &str) {
        self.mark(physical, Presence::Confirmed);
    }

    fn lose(&self, physical: &str) {
        self.mark(physical, Presence::Deleted);
    }

    fn forget(&self, physical: &str) {
        let mut known = self.known.write().unwrap_or_else(PoisonError::into_inner);
        known.remove(physical);
    }

    fn presence(&self, physical: &str) -> Option<Presence> {
        let known = self.known.read().unwrap_or_else(PoisonError::into_inner);
        known.get(physical).copied()
    }

    /// 索引或别名存在时记为已确认。不存在时，确认后被外部删除的返回 `Unavailable`（relay 重新 `ensure_index` 即恢复），从未确认过的返回 `InvalidRequest`。
    async fn require(&self, index: &str, physical: &str) -> Result<(), SearchError> {
        let presence = self.presence(physical);
        if presence == Some(Presence::Confirmed) {
            return Ok(());
        }
        let reply = self
            .http
            .json::<Value, Value>(Method::HEAD, physical, None, "index exists")
            .await?;
        match reply {
            Reply::Ok(_) => {
                self.remember(physical);
                Ok(())
            }
            Reply::NotFound if presence == Some(Presence::Deleted) => Err(SearchError::Unavailable),
            Reply::NotFound => Err(missing_index(index)),
            other => other.ok(&self.http, "index exists").map(drop),
        }
    }

    /// 删除物理索引，供别名切换后回收被替换的索引与测试清理；索引不存在时视为成功，后续写入重新触发探测。
    pub(crate) async fn drop_index(&self, index: &str) -> Result<(), SearchError> {
        let physical = self.physical(index)?;
        self.forget(&physical);
        let reply = self
            .http
            .json::<Value, Value>(Method::DELETE, &physical, None, "delete index")
            .await?;
        match reply {
            Reply::NotFound => Ok(()),
            other => other.ok(&self.http, "delete index").map(drop),
        }
    }
}

/// 只取错误回包的 `error.type` 做分类，回包原文不进入返回值。
pub(crate) fn error_type(text: &str) -> Option<String> {
    let body: Value = serde_json::from_str(text).ok()?;
    body.get("error")?.get("type")?.as_str().map(str::to_owned)
}

pub(crate) fn missing_index(index: &str) -> SearchError {
    SearchError::invalid(format!(
        "index {index} does not exist; call ensure_index first"
    ))
}

/// 两个公开引擎的 trait 实现只是转发到 `Cluster`。
macro_rules! delegate_engine {
    ($engine:ident) => {
        impl $crate::search::Engine for $engine {
            fn capabilities(&self) -> $crate::search::EngineCapabilities {
                self.0.capabilities()
            }
        }

        impl $crate::search::SearchEngine for $engine {
            async fn search(
                &self,
                schema: &$crate::search::IndexSchema,
                request: &$crate::search::SearchRequest,
            ) -> Result<$crate::search::SearchHits, $crate::search::SearchError> {
                self.0.search(schema, request).await
            }
        }

        #[cfg(feature = "analytics")]
        impl $crate::analytics::AnalyticsEngine for $engine {
            async fn analyze(
                &self,
                query: &$crate::analytics::AnalyticsQuery,
            ) -> Result<$crate::analytics::AnalyticsRows, $crate::search::SearchError> {
                self.0.analyze(query).await
            }

            async fn raw(
                &self,
                query: &$crate::analytics::RawQuery,
            ) -> Result<$crate::analytics::AnalyticsRows, $crate::search::SearchError> {
                self.0.raw(query).await
            }
        }

        impl $crate::search::IndexWriter for $engine {
            async fn ensure_index(
                &self,
                schema: &$crate::search::IndexSchema,
            ) -> Result<(), $crate::search::SearchError> {
                self.0.ensure_index(schema).await
            }

            async fn upsert(
                &self,
                index: &str,
                key: &str,
                version: u64,
                document: serde_json::Value,
            ) -> Result<$crate::search::OperationOutcome, $crate::search::SearchError> {
                self.0.upsert(index, key, version, document).await
            }

            async fn delete(
                &self,
                index: &str,
                key: &str,
                version: u64,
            ) -> Result<$crate::search::OperationOutcome, $crate::search::SearchError> {
                self.0.delete(index, key, version).await
            }

            async fn upsert_batch(
                &self,
                index: &str,
                ops: Vec<$crate::search::IndexOperation>,
            ) -> Result<Vec<$crate::search::OperationOutcome>, $crate::search::SearchError> {
                self.0.write_batch(index, ops).await
            }

            async fn flush(&self, index: &str) -> Result<(), $crate::search::SearchError> {
                self.0.flush(index).await
            }

            async fn swap_alias(
                &self,
                alias: &str,
                new_physical: &str,
            ) -> Result<Option<String>, $crate::search::SearchError> {
                self.0.swap_alias(alias, new_physical).await
            }

            async fn alias_target(
                &self,
                alias: &str,
            ) -> Result<Option<String>, $crate::search::SearchError> {
                self.0.alias_target(alias).await
            }

            async fn drop_index(&self, index: &str) -> Result<(), $crate::search::SearchError> {
                self.0.drop_index(index).await
            }
        }
    };
}

#[cfg(feature = "search-opensearch")]
pub(crate) use delegate_engine;

/// Elasticsearch 8.x/9.x。原生 SQL 走 `_sql`。
#[cfg(feature = "search-elasticsearch")]
pub struct ElasticsearchEngine(Box<Cluster>);

#[cfg(feature = "search-elasticsearch")]
impl ElasticsearchEngine {
    /// `url` 可带 `user:password@`，会被移到 Basic 认证头；`options.auth` 优先。
    pub fn new(url: &str, options: ElasticsearchOptions) -> Result<Self, SearchError> {
        Cluster::new(Flavor::Elasticsearch, url, options).map(|cluster| Self(Box::new(cluster)))
    }
}

#[cfg(feature = "search-elasticsearch")]
delegate_engine!(ElasticsearchEngine);
