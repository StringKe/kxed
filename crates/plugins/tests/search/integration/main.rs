#[cfg(feature = "analytics-clickhouse")]
mod clickhouse;
#[cfg(feature = "analytics-clickhouse")]
mod clickhouse_status;
mod contract;
#[cfg(any(feature = "search-elasticsearch", feature = "search-opensearch"))]
mod elasticsearch;
#[cfg(feature = "search-elasticsearch")]
mod elasticsearch_replies;
#[cfg(feature = "search-elasticsearch")]
mod elasticsearch_sql;
#[cfg(feature = "search-elasticsearch")]
mod elasticsearch_status;
#[cfg(all(
    feature = "search-elasticsearch",
    feature = "search-opensearch",
    feature = "analytics-clickhouse",
    feature = "search-meilisearch",
    feature = "search-typesense"
))]
mod engine_outage;
#[cfg(feature = "search-elasticsearch")]
mod engine_version;
#[cfg(all(
    feature = "search-elasticsearch",
    feature = "search-opensearch",
    feature = "analytics-clickhouse",
    feature = "search-meilisearch",
    feature = "search-typesense",
    feature = "analytics-lake"
))]
mod engines;
#[cfg(all(feature = "search-meilisearch", feature = "search-typesense"))]
mod external_contract;
#[cfg(feature = "analytics-lake")]
mod lake;
#[cfg(feature = "search-meilisearch")]
mod meilisearch;
#[cfg(feature = "search-meilisearch")]
mod meilisearch_status;
#[cfg(feature = "search-opensearch")]
mod opensearch_sql;
mod plugin;
#[cfg(all(
    feature = "search-elasticsearch",
    feature = "search-opensearch",
    feature = "analytics-clickhouse",
    feature = "search-meilisearch",
    feature = "search-typesense"
))]
mod reindex_engines;
#[cfg(feature = "search-elasticsearch")]
mod startup_index;
mod support;
mod sync;
#[cfg(any(feature = "search-elasticsearch", feature = "search-meilisearch"))]
mod sync_config;
#[cfg(feature = "search-elasticsearch")]
mod sync_processes;
#[cfg(feature = "search-typesense")]
mod typesense;
#[cfg(feature = "search-typesense")]
mod typesense_status;
