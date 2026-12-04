//! SeaORM 业务数据的检索与分析层：检索返回有序 key 再回表，分析直接返回聚合行，引擎按能力 trait 实现，写入同步只对实现 `IndexWriter` 的引擎开放。

mod analytics;
#[cfg(feature = "search-clickhouse")]
mod clickhouse;
mod commands;
mod condition;
mod config;
mod configured_search_engine;
mod ctx;
mod database;
#[cfg(any(feature = "search-elasticsearch", feature = "search-opensearch"))]
mod elasticsearch;
mod engine;
mod error;
#[cfg(all(
    feature = "fuzz",
    feature = "search-meilisearch",
    feature = "search-typesense",
    feature = "search-lake"
))]
#[doc(hidden)]
pub mod fuzz_entry;
mod handle;
#[cfg(any(
    feature = "search-elasticsearch",
    feature = "search-opensearch",
    feature = "search-clickhouse",
    feature = "search-meilisearch",
    feature = "search-typesense",
    feature = "search-lake"
))]
mod http;
mod hydrate;
#[cfg(feature = "search-lake")]
mod lake;
pub(crate) use crate::log_gate;
#[cfg(feature = "search-meilisearch")]
mod meilisearch;
mod memory;
mod plugin;
mod request;
mod schema;
mod searchable;
pub mod sync;
#[cfg(feature = "search-typesense")]
mod typesense;
mod unprepared;

pub use analytics::{
    AnalyticsOrder, AnalyticsQuery, AnalyticsRows, ColumnMeta, ColumnRole, Comparison, Dimension,
    Having, Interval, Metric, RawQuery, DEFAULT_ANALYTICS_ROWS, MAX_ANALYTICS_ROWS,
};
#[cfg(feature = "search-clickhouse")]
#[cfg_attr(docsrs, doc(cfg(feature = "search-clickhouse")))]
pub use clickhouse::{ClickHouseConfig, ClickHouseEngine, ClickHouseOptions};
pub use condition::scope_condition;
pub use config::{AnalyticsConfig, SearchConfig, SearchEngineKind};
pub use configured_search_engine::ConfiguredSearchEngine;
pub use ctx::AppCtxSearch;
pub use database::{DatabaseEngine, DEFAULT_TEXT_SEARCH_CONFIG};
#[cfg(feature = "search-elasticsearch")]
#[cfg_attr(docsrs, doc(cfg(feature = "search-elasticsearch")))]
pub use elasticsearch::ElasticsearchEngine;
#[cfg(feature = "search-opensearch")]
#[cfg_attr(docsrs, doc(cfg(feature = "search-opensearch")))]
pub use elasticsearch::OpenSearchEngine;
#[cfg(any(feature = "search-elasticsearch", feature = "search-opensearch"))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(feature = "search-elasticsearch", feature = "search-opensearch")))
)]
pub use elasticsearch::{
    ClusterAuth, ClusterConfig, ElasticsearchOptions, OpenSearchOptions, Refresh, RefreshSetting,
};
pub use engine::{
    AnalyticsEngine, Engine, EngineCapabilities, IndexOperation, IndexWriter, OperationOutcome,
    SearchEngine,
};
pub use error::SearchError;
pub use handle::{Search, SearchLimits, SearchPage};
pub use hydrate::{hydrate, Hydrated};
#[cfg(feature = "search-lake")]
#[cfg_attr(docsrs, doc(cfg(feature = "search-lake")))]
pub use lake::{
    LakeConfig, LakeEngine, LakeTable, TextMatch, TextMatchSetting, DEFAULT_LAKE_QUERY_TIMEOUT,
    MAX_LAKE_QUERY_TIMEOUT,
};
#[cfg(feature = "search-meilisearch")]
#[cfg_attr(docsrs, doc(cfg(feature = "search-meilisearch")))]
pub use meilisearch::{MeilisearchConfig, MeilisearchEngine};
pub use memory::MemoryEngine;
pub use plugin::{SearchCapability, SearchPlugin};
pub use request::{
    Filter, FilterValue, Scope, SearchHits, SearchRequest, Sort, SortOrder, Total, DEFAULT_LIMIT,
    MAX_IN_VALUES, MAX_LIMIT, MAX_TEXT_BYTES, MAX_WINDOW,
};
pub use schema::{FieldType, IndexSchema};
pub use searchable::Searchable;
#[cfg(feature = "search-typesense")]
#[cfg_attr(docsrs, doc(cfg(feature = "search-typesense")))]
pub use typesense::{TypesenseConfig, TypesenseEngine};
