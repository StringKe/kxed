#[cfg(feature = "search-elasticsearch")]
#[cfg_attr(docsrs, doc(cfg(feature = "search-elasticsearch")))]
pub use kxed_plugins::search::ElasticsearchEngine;
#[cfg(feature = "search-opensearch")]
#[cfg_attr(docsrs, doc(cfg(feature = "search-opensearch")))]
pub use kxed_plugins::search::OpenSearchEngine;
pub use kxed_plugins::search::{
    hydrate, scope_condition, sync, AnalyticsConfig, AppCtxSearch, ConfiguredSearchEngine,
    DatabaseEngine, Engine, EngineCapabilities, FieldType, Filter, FilterValue, Hydrated,
    IndexOperation, IndexSchema, IndexWriter, MemoryEngine, OperationOutcome, Scope, Search,
    SearchCapability, SearchConfig, SearchEngine, SearchEngineKind, SearchError, SearchHits,
    SearchLimits, SearchPage, SearchPlugin, SearchRequest, SearchSyncStore, SearchSyncTables,
    Searchable, Sort, SortOrder, SqlSearchSyncStore, Total, DEFAULT_LIMIT,
    DEFAULT_TEXT_SEARCH_CONFIG, MAX_IN_VALUES, MAX_LIMIT, MAX_TEXT_BYTES, MAX_WINDOW,
};
#[cfg(any(feature = "search-elasticsearch", feature = "search-opensearch"))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(feature = "search-elasticsearch", feature = "search-opensearch")))
)]
pub use kxed_plugins::search::{
    ClusterAuth, ClusterConfig, ElasticsearchOptions, OpenSearchOptions, Refresh, RefreshSetting,
};
#[cfg(feature = "search-meilisearch")]
#[cfg_attr(docsrs, doc(cfg(feature = "search-meilisearch")))]
pub use kxed_plugins::search::{MeilisearchConfig, MeilisearchEngine};
#[cfg(feature = "search-typesense")]
#[cfg_attr(docsrs, doc(cfg(feature = "search-typesense")))]
pub use kxed_plugins::search::{TypesenseConfig, TypesenseEngine};
