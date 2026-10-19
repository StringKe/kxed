//! SeaORM 业务数据的检索与分析层：检索返回有序 key 再回表，分析直接返回聚合行，
//! 引擎按能力 trait 实现，写入同步只对实现 `IndexWriter` 的引擎开放。

#![cfg_attr(docsrs, feature(doc_cfg))]

mod analytics;
#[cfg(feature = "clickhouse")]
mod clickhouse;
mod commands;
mod condition;
mod config;
mod configured_search_engine;
mod ctx;
mod database;
#[cfg(any(feature = "elasticsearch", feature = "opensearch"))]
mod elasticsearch;
mod engine;
mod error;
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub mod fuzz_entry;
mod handle;
#[cfg(any(
    feature = "elasticsearch",
    feature = "opensearch",
    feature = "clickhouse",
    feature = "meilisearch",
    feature = "typesense",
    feature = "lake"
))]
mod http;
mod hydrate;
#[cfg(feature = "lake")]
mod lake;
mod log_gate;
#[cfg(feature = "meilisearch")]
mod meilisearch;
mod memory;
mod plugin;
mod request;
mod schema;
mod searchable;
pub mod sync;
#[cfg(feature = "typesense")]
mod typesense;
mod unprepared;

pub use analytics::{
    AnalyticsOrder, AnalyticsQuery, AnalyticsRows, ColumnMeta, ColumnRole, Comparison, Dimension,
    Having, Interval, Metric, RawQuery, DEFAULT_ANALYTICS_ROWS, MAX_ANALYTICS_ROWS,
};
#[cfg(feature = "clickhouse")]
#[cfg_attr(docsrs, doc(cfg(feature = "clickhouse")))]
pub use clickhouse::{ClickHouseConfig, ClickHouseEngine, ClickHouseOptions};
pub use condition::scope_condition;
pub use config::{AnalyticsConfig, SearchConfig, SearchEngineKind};
pub use configured_search_engine::ConfiguredSearchEngine;
pub use ctx::AppCtxSearch;
pub use database::{DatabaseEngine, DEFAULT_TEXT_SEARCH_CONFIG};
#[cfg(feature = "elasticsearch")]
#[cfg_attr(docsrs, doc(cfg(feature = "elasticsearch")))]
pub use elasticsearch::ElasticsearchEngine;
#[cfg(feature = "opensearch")]
#[cfg_attr(docsrs, doc(cfg(feature = "opensearch")))]
pub use elasticsearch::OpenSearchEngine;
#[cfg(any(feature = "elasticsearch", feature = "opensearch"))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(feature = "elasticsearch", feature = "opensearch")))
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
#[cfg(feature = "lake")]
#[cfg_attr(docsrs, doc(cfg(feature = "lake")))]
pub use lake::{
    LakeConfig, LakeEngine, LakeTable, TextMatch, TextMatchSetting, DEFAULT_LAKE_QUERY_TIMEOUT,
    MAX_LAKE_QUERY_TIMEOUT,
};
#[cfg(feature = "meilisearch")]
#[cfg_attr(docsrs, doc(cfg(feature = "meilisearch")))]
pub use meilisearch::{MeilisearchConfig, MeilisearchEngine};
pub use memory::MemoryEngine;
pub use plugin::{SearchCapability, SearchPlugin};
pub use request::{
    Filter, FilterValue, Scope, SearchHits, SearchRequest, Sort, SortOrder, Total, DEFAULT_LIMIT,
    MAX_IN_VALUES, MAX_LIMIT, MAX_TEXT_BYTES, MAX_WINDOW,
};
pub use schema::{FieldType, IndexSchema};
pub use searchable::Searchable;
#[cfg(feature = "typesense")]
#[cfg_attr(docsrs, doc(cfg(feature = "typesense")))]
pub use typesense::{TypesenseConfig, TypesenseEngine};
