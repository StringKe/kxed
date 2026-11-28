use kxed::plugins::search::{
    Engine, EngineCapabilities, IndexSchema, IndexWriter, MemoryEngine, OperationOutcome,
    SearchEngine, SearchError, SearchHits, SearchRequest,
};
use kxed::serde_json::Value;

const MAX_BATCH_DOCS: u32 = 64;

/// SQL 引擎没有可配置的批上限；包装 MemoryEngine 并收紧 `max_batch_bytes`，让超大文档走 dead letter。
pub(super) struct Capped {
    inner: MemoryEngine,
    max_batch_bytes: u64,
}

impl Capped {
    pub(super) fn new(max_batch_bytes: u64) -> Self {
        Self {
            inner: MemoryEngine::new(),
            max_batch_bytes,
        }
    }
}

impl Engine for Capped {
    fn capabilities(&self) -> EngineCapabilities {
        EngineCapabilities {
            max_batch_docs: MAX_BATCH_DOCS,
            max_batch_bytes: self.max_batch_bytes,
            ..self.inner.capabilities()
        }
    }
}

impl SearchEngine for Capped {
    async fn search(
        &self,
        schema: &IndexSchema,
        request: &SearchRequest,
    ) -> Result<SearchHits, SearchError> {
        self.inner.search(schema, request).await
    }
}

impl IndexWriter for Capped {
    async fn ensure_index(&self, schema: &IndexSchema) -> Result<(), SearchError> {
        self.inner.ensure_index(schema).await
    }

    async fn upsert(
        &self,
        index: &str,
        key: &str,
        version: u64,
        document: Value,
    ) -> Result<OperationOutcome, SearchError> {
        self.inner.upsert(index, key, version, document).await
    }

    async fn delete(
        &self,
        index: &str,
        key: &str,
        version: u64,
    ) -> Result<OperationOutcome, SearchError> {
        self.inner.delete(index, key, version).await
    }

    async fn flush(&self, index: &str) -> Result<(), SearchError> {
        self.inner.flush(index).await
    }
}
