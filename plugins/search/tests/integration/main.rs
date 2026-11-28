#[cfg(feature = "clickhouse")]
mod clickhouse;
#[cfg(feature = "clickhouse")]
mod clickhouse_status;
mod contract;
#[cfg(any(feature = "elasticsearch", feature = "opensearch"))]
mod elasticsearch;
#[cfg(feature = "elasticsearch")]
mod elasticsearch_replies;
#[cfg(feature = "elasticsearch")]
mod elasticsearch_sql;
#[cfg(feature = "elasticsearch")]
mod elasticsearch_status;
#[cfg(all(
    feature = "elasticsearch",
    feature = "opensearch",
    feature = "clickhouse",
    feature = "meilisearch",
    feature = "typesense"
))]
mod engine_outage;
#[cfg(feature = "elasticsearch")]
mod engine_version;
#[cfg(all(
    feature = "elasticsearch",
    feature = "opensearch",
    feature = "clickhouse",
    feature = "meilisearch",
    feature = "typesense",
    feature = "lake"
))]
mod engines;
#[cfg(all(feature = "meilisearch", feature = "typesense"))]
mod external_contract;
#[cfg(feature = "lake")]
mod lake;
#[cfg(feature = "meilisearch")]
mod meilisearch;
#[cfg(feature = "meilisearch")]
mod meilisearch_status;
#[cfg(feature = "opensearch")]
mod opensearch_sql;
mod plugin;
#[cfg(all(
    feature = "elasticsearch",
    feature = "opensearch",
    feature = "clickhouse",
    feature = "meilisearch",
    feature = "typesense"
))]
mod reindex_engines;
#[cfg(feature = "elasticsearch")]
mod startup_index;
mod support;
mod sync;
#[cfg(any(feature = "elasticsearch", feature = "meilisearch"))]
mod sync_config;
#[cfg(feature = "elasticsearch")]
mod sync_processes;
#[cfg(feature = "typesense")]
mod typesense;
#[cfg(feature = "typesense")]
mod typesense_status;
