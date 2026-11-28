#[cfg(feature = "search-elasticsearch")]
#[cfg_attr(docsrs, doc(cfg(feature = "search-elasticsearch")))]
pub use kxed_plugins::search::ElasticsearchEngine;
#[cfg(feature = "search-opensearch")]
#[cfg_attr(docsrs, doc(cfg(feature = "search-opensearch")))]
pub use kxed_plugins::search::OpenSearchEngine;
pub use kxed_plugins::search::{
    hydrate, scope_condition, sync, AnalyticsConfig, AnalyticsEngine, AnalyticsOrder,
    AnalyticsQuery, AnalyticsRows, AppCtxSearch, ColumnMeta, ColumnRole, Comparison,
    ConfiguredSearchEngine, DatabaseEngine, Dimension, Engine, EngineCapabilities, FieldType,
    Filter, FilterValue, Having, Hydrated, IndexOperation, IndexSchema, IndexWriter, Interval,
    MemoryEngine, Metric, OperationOutcome, RawQuery, Scope, Search, SearchCapability,
    SearchConfig, SearchEngine, SearchEngineKind, SearchError, SearchHits, SearchLimits,
    SearchPage, SearchPlugin, SearchRequest, Searchable, Sort, SortOrder, Total,
    DEFAULT_ANALYTICS_ROWS, DEFAULT_LIMIT, DEFAULT_TEXT_SEARCH_CONFIG, MAX_ANALYTICS_ROWS,
    MAX_IN_VALUES, MAX_LIMIT, MAX_TEXT_BYTES, MAX_WINDOW,
};
#[cfg(feature = "search-clickhouse")]
#[cfg_attr(docsrs, doc(cfg(feature = "search-clickhouse")))]
pub use kxed_plugins::search::{ClickHouseConfig, ClickHouseEngine, ClickHouseOptions};
#[cfg(any(feature = "search-elasticsearch", feature = "search-opensearch"))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(feature = "search-elasticsearch", feature = "search-opensearch")))
)]
pub use kxed_plugins::search::{
    ClusterAuth, ClusterConfig, ElasticsearchOptions, OpenSearchOptions, Refresh, RefreshSetting,
};
#[cfg(feature = "search-lake")]
#[cfg_attr(docsrs, doc(cfg(feature = "search-lake")))]
pub use kxed_plugins::search::{
    LakeConfig, LakeEngine, LakeTable, TextMatch, TextMatchSetting, DEFAULT_LAKE_QUERY_TIMEOUT,
    MAX_LAKE_QUERY_TIMEOUT,
};
#[cfg(feature = "search-meilisearch")]
#[cfg_attr(docsrs, doc(cfg(feature = "search-meilisearch")))]
pub use kxed_plugins::search::{MeilisearchConfig, MeilisearchEngine};
#[cfg(feature = "search-typesense")]
#[cfg_attr(docsrs, doc(cfg(feature = "search-typesense")))]
pub use kxed_plugins::search::{TypesenseConfig, TypesenseEngine};
