use crate::{
    AnalyticsEngine, AnalyticsQuery, AnalyticsRows, DatabaseEngine, Engine, EngineCapabilities,
    IndexOperation, IndexSchema, IndexWriter, MemoryEngine, OperationOutcome, RawQuery,
    SearchEngine, SearchError, SearchHits, SearchRequest,
};
use serde_json::Value;

/// `SearchPlugin` 按 `search.engine` 选出的引擎，经 `Search` 句柄暴露给业务代码。
pub enum ConfiguredSearchEngine {
    Memory(MemoryEngine),
    Database(DatabaseEngine),
    #[cfg(feature = "elasticsearch")]
    Elasticsearch(crate::ElasticsearchEngine),
    #[cfg(feature = "opensearch")]
    OpenSearch(crate::OpenSearchEngine),
    #[cfg(feature = "clickhouse")]
    ClickHouse(crate::ClickHouseEngine),
    #[cfg(feature = "meilisearch")]
    Meilisearch(crate::MeilisearchEngine),
    #[cfg(feature = "typesense")]
    Typesense(crate::TypesenseEngine),
}

/// 对每个可写引擎展开同一段调用；只读引擎在 `readonly` 分支里单独给出结果。
macro_rules! each {
    ($self:ident, $engine:ident => $body:expr) => {
        match $self {
            ConfiguredSearchEngine::Memory($engine) => $body,
            ConfiguredSearchEngine::Database($engine) => $body,
            #[cfg(feature = "elasticsearch")]
            ConfiguredSearchEngine::Elasticsearch($engine) => $body,
            #[cfg(feature = "opensearch")]
            ConfiguredSearchEngine::OpenSearch($engine) => $body,
            #[cfg(feature = "clickhouse")]
            ConfiguredSearchEngine::ClickHouse($engine) => $body,
            #[cfg(feature = "meilisearch")]
            ConfiguredSearchEngine::Meilisearch($engine) => $body,
            #[cfg(feature = "typesense")]
            ConfiguredSearchEngine::Typesense($engine) => $body,
        }
    };
}

impl Engine for ConfiguredSearchEngine {
    fn capabilities(&self) -> EngineCapabilities {
        each!(self, engine => engine.capabilities())
    }
}

impl SearchEngine for ConfiguredSearchEngine {
    async fn search(
        &self,
        schema: &IndexSchema,
        request: &SearchRequest,
    ) -> Result<SearchHits, SearchError> {
        each!(self, engine => engine.search(schema, request).await)
    }
}

impl AnalyticsEngine for ConfiguredSearchEngine {
    async fn analyze(&self, query: &AnalyticsQuery) -> Result<AnalyticsRows, SearchError> {
        each!(self, engine => engine.analyze(query).await)
    }

    async fn raw(&self, query: &RawQuery) -> Result<AnalyticsRows, SearchError> {
        each!(self, engine => engine.raw(query).await)
    }
}

impl IndexWriter for ConfiguredSearchEngine {
    async fn ensure_index(&self, schema: &IndexSchema) -> Result<(), SearchError> {
        each!(self, engine => engine.ensure_index(schema).await)
    }

    async fn upsert(
        &self,
        index: &str,
        key: &str,
        version: u64,
        document: Value,
    ) -> Result<OperationOutcome, SearchError> {
        each!(self, engine => engine.upsert(index, key, version, document).await)
    }

    async fn delete(
        &self,
        index: &str,
        key: &str,
        version: u64,
    ) -> Result<OperationOutcome, SearchError> {
        each!(self, engine => engine.delete(index, key, version).await)
    }

    async fn upsert_batch(
        &self,
        index: &str,
        ops: Vec<IndexOperation>,
    ) -> Result<Vec<OperationOutcome>, SearchError> {
        each!(self, engine => engine.upsert_batch(index, ops).await)
    }

    async fn flush(&self, index: &str) -> Result<(), SearchError> {
        each!(self, engine => engine.flush(index).await)
    }

    async fn swap_alias(&self, alias: &str, physical: &str) -> Result<Option<String>, SearchError> {
        each!(self, engine => engine.swap_alias(alias, physical).await)
    }

    async fn alias_target(&self, alias: &str) -> Result<Option<String>, SearchError> {
        each!(self, engine => engine.alias_target(alias).await)
    }

    async fn drop_index(&self, index: &str) -> Result<(), SearchError> {
        each!(self, engine => engine.drop_index(index).await)
    }
}
