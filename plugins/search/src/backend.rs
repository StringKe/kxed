use crate::{
    AnalyticsEngine, AnalyticsQuery, AnalyticsRows, DatabaseEngine, Engine, EngineCaps, IndexOp,
    IndexSchema, IndexWriter, MemoryEngine, OpOutcome, RawQuery, SearchEngine, SearchError,
    SearchHits, SearchRequest,
};
use serde_json::Value;

/// `SearchPlugin` 按 `search.engine` 选出的引擎，经 `Search` 句柄暴露给业务代码。
pub enum SearchBackend {
    Memory(MemoryEngine),
    Database(DatabaseEngine),
}

impl Engine for SearchBackend {
    fn caps(&self) -> EngineCaps {
        match self {
            Self::Memory(engine) => engine.caps(),
            Self::Database(engine) => engine.caps(),
        }
    }
}

impl SearchEngine for SearchBackend {
    async fn search(
        &self,
        schema: &IndexSchema,
        request: &SearchRequest,
    ) -> Result<SearchHits, SearchError> {
        match self {
            Self::Memory(engine) => engine.search(schema, request).await,
            Self::Database(engine) => engine.search(schema, request).await,
        }
    }
}

impl AnalyticsEngine for SearchBackend {
    async fn analyze(&self, query: &AnalyticsQuery) -> Result<AnalyticsRows, SearchError> {
        match self {
            Self::Memory(engine) => engine.analyze(query).await,
            Self::Database(engine) => engine.analyze(query).await,
        }
    }

    async fn raw(&self, query: &RawQuery) -> Result<AnalyticsRows, SearchError> {
        match self {
            Self::Memory(engine) => engine.raw(query).await,
            Self::Database(engine) => engine.raw(query).await,
        }
    }
}

impl IndexWriter for SearchBackend {
    async fn ensure_index(&self, schema: &IndexSchema) -> Result<(), SearchError> {
        match self {
            Self::Memory(engine) => engine.ensure_index(schema).await,
            Self::Database(engine) => engine.ensure_index(schema).await,
        }
    }

    async fn upsert(
        &self,
        index: &str,
        key: &str,
        version: u64,
        document: Value,
    ) -> Result<OpOutcome, SearchError> {
        match self {
            Self::Memory(engine) => engine.upsert(index, key, version, document).await,
            Self::Database(engine) => engine.upsert(index, key, version, document).await,
        }
    }

    async fn delete(&self, index: &str, key: &str, version: u64) -> Result<OpOutcome, SearchError> {
        match self {
            Self::Memory(engine) => engine.delete(index, key, version).await,
            Self::Database(engine) => engine.delete(index, key, version).await,
        }
    }

    async fn upsert_batch(
        &self,
        index: &str,
        ops: Vec<IndexOp>,
    ) -> Result<Vec<OpOutcome>, SearchError> {
        match self {
            Self::Memory(engine) => engine.upsert_batch(index, ops).await,
            Self::Database(engine) => engine.upsert_batch(index, ops).await,
        }
    }

    async fn flush(&self, index: &str) -> Result<(), SearchError> {
        match self {
            Self::Memory(engine) => engine.flush(index).await,
            Self::Database(engine) => engine.flush(index).await,
        }
    }
}
