#[cfg(feature = "search-elasticsearch")]
pub use kxed_plugins::search::ElasticsearchEngine;
#[cfg(feature = "search-opensearch")]
pub use kxed_plugins::search::OpenSearchEngine;
pub use kxed_plugins::search::{
    AnalyticsConfig, AppCtxSearch, ConfiguredSearchEngine, DEFAULT_LIMIT,
    DEFAULT_TEXT_SEARCH_CONFIG, DatabaseEngine, Engine, EngineCapabilities, FieldType, Filter,
    FilterValue, Hydrated, IndexOperation, IndexSchema, IndexWriter, MAX_IN_VALUES, MAX_LIMIT,
    MAX_TEXT_BYTES, MAX_WINDOW, MemoryEngine, OperationOutcome, Scope, Search, SearchCapability,
    SearchConfig, SearchEngine, SearchEngineKind, SearchError, SearchHits, SearchLimits,
    SearchPage, SearchPlugin, SearchRequest, SearchSyncStore, SearchSyncTables, Searchable, Sort,
    SortOrder, SqlSearchSyncStore, Total, hydrate, scope_condition, sync,
};
#[cfg(any(feature = "search-elasticsearch", feature = "search-opensearch"))]
pub use kxed_plugins::search::{
    ClusterAuth, ClusterConfig, ElasticsearchOptions, OpenSearchOptions, Refresh, RefreshSetting,
};
#[cfg(feature = "search-meilisearch")]
pub use kxed_plugins::search::{MeilisearchConfig, MeilisearchEngine};
#[cfg(feature = "search-typesense")]
pub use kxed_plugins::search::{TypesenseConfig, TypesenseEngine};
