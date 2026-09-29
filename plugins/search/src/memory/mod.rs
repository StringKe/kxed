//! 进程内索引，供测试、示例与单进程开发使用。它不持久化，也不跨进程共享。

mod aggregate;
mod matching;
mod text;

use crate::{
    AnalyticsEngine, AnalyticsQuery, AnalyticsRows, Engine, EngineCaps, IndexSchema, IndexWriter,
    OpOutcome, SearchEngine, SearchError, SearchHits, SearchRequest, Total, MAX_ANALYTICS_ROWS,
    MAX_LIMIT,
};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{PoisonError, RwLock};
use std::time::Instant;

const MAX_BATCH_DOCS: u32 = 10_000;
const MAX_BATCH_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Default)]
pub struct MemoryEngine {
    indexes: RwLock<HashMap<String, MemoryIndex>>,
}

struct MemoryIndex {
    schema: IndexSchema,
    entries: HashMap<String, Entry>,
}

/// 删除留下墓碑并保留版本号，晚到的旧版本 upsert 才能被识别并丢弃。
struct Entry {
    version: u64,
    document: Option<Value>,
}

impl MemoryEngine {
    pub fn new() -> Self {
        Self::default()
    }

    fn write(
        &self,
        index: &str,
        key: &str,
        version: u64,
        document: Option<Value>,
    ) -> Result<OpOutcome, SearchError> {
        let mut indexes = self.indexes.write().unwrap_or_else(PoisonError::into_inner);
        let index = indexes.get_mut(index).ok_or_else(|| missing_index(index))?;
        let outdated = index
            .entries
            .get(key)
            .is_some_and(|entry| entry.version >= version);
        if outdated {
            return Ok(OpOutcome::Ignored);
        }
        index
            .entries
            .insert(key.to_owned(), Entry { version, document });
        Ok(OpOutcome::Applied)
    }

    fn search_now(
        &self,
        schema: &IndexSchema,
        request: &SearchRequest,
    ) -> Result<SearchHits, SearchError> {
        let started = Instant::now();
        request.validate(schema, MAX_LIMIT)?;
        let indexes = self.indexes.read().unwrap_or_else(PoisonError::into_inner);
        let index = indexes
            .get(schema.index())
            .ok_or_else(|| missing_index(schema.index()))?;
        let terms = text::tokenize(request.query_text());
        let mut matched: Vec<(&str, u32, &Value)> = index
            .entries
            .iter()
            .filter_map(|(key, entry)| {
                let document = entry.document.as_ref()?;
                if !request
                    .all_filters()
                    .all(|filter| matching::matches(document, filter))
                {
                    return None;
                }
                let score = if terms.is_empty() {
                    0
                } else {
                    text::score(document, index.schema.searchable_fields(), &terms)?
                };
                Some((key.as_str(), score, document))
            })
            .collect();
        matched.sort_by(|left, right| {
            matching::by_sorts(left.2, right.2, request.sorts())
                .then_with(|| right.1.cmp(&left.1))
                .then_with(|| matching::by_key(left.0, right.0))
        });
        let total = Total::Exact(matched.len() as u64);
        let keys = matched
            .into_iter()
            .skip(request.offset() as usize)
            .take(request.limit() as usize)
            .map(|(key, _, _)| key.to_owned())
            .collect();
        Ok(SearchHits {
            keys,
            total,
            took: started.elapsed(),
        })
    }

    fn analyze_now(&self, query: &AnalyticsQuery) -> Result<AnalyticsRows, SearchError> {
        query.validate(MAX_ANALYTICS_ROWS)?;
        let indexes = self.indexes.read().unwrap_or_else(PoisonError::into_inner);
        let index = indexes
            .get(query.source().index())
            .ok_or_else(|| missing_index(query.source().index()))?;
        let documents = index
            .entries
            .values()
            .filter_map(|entry| entry.document.as_ref());
        Ok(aggregate::aggregate(documents, query))
    }
}

impl Engine for MemoryEngine {
    fn caps(&self) -> EngineCaps {
        EngineCaps {
            relevance: true,
            full_text: true,
            filters: true,
            external_versions: true,
            raw_sql: false,
            max_batch_docs: MAX_BATCH_DOCS,
            max_batch_bytes: MAX_BATCH_BYTES,
        }
    }
}

impl SearchEngine for MemoryEngine {
    async fn search(
        &self,
        schema: &IndexSchema,
        request: &SearchRequest,
    ) -> Result<SearchHits, SearchError> {
        self.search_now(schema, request)
    }
}

impl AnalyticsEngine for MemoryEngine {
    async fn analyze(&self, query: &AnalyticsQuery) -> Result<AnalyticsRows, SearchError> {
        self.analyze_now(query)
    }
}

impl IndexWriter for MemoryEngine {
    async fn ensure_index(&self, schema: &IndexSchema) -> Result<(), SearchError> {
        let mut indexes = self.indexes.write().unwrap_or_else(PoisonError::into_inner);
        match indexes.get_mut(schema.index()) {
            Some(index) => index.schema = schema.clone(),
            None => {
                indexes.insert(
                    schema.index().to_owned(),
                    MemoryIndex {
                        schema: schema.clone(),
                        entries: HashMap::new(),
                    },
                );
            }
        }
        Ok(())
    }

    async fn upsert(
        &self,
        index: &str,
        key: &str,
        version: u64,
        document: Value,
    ) -> Result<OpOutcome, SearchError> {
        if !document.is_object() {
            return Err(SearchError::invalid("a document must be a JSON object"));
        }
        self.write(index, key, version, Some(document))
    }

    async fn delete(&self, index: &str, key: &str, version: u64) -> Result<OpOutcome, SearchError> {
        self.write(index, key, version, None)
    }

    async fn flush(&self, index: &str) -> Result<(), SearchError> {
        let indexes = self.indexes.read().unwrap_or_else(PoisonError::into_inner);
        if indexes.contains_key(index) {
            Ok(())
        } else {
            Err(missing_index(index))
        }
    }
}

fn missing_index(index: &str) -> SearchError {
    SearchError::invalid(format!(
        "index {index} does not exist; call ensure_index first"
    ))
}
