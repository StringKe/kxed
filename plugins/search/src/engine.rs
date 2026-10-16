use crate::{
    AnalyticsQuery, AnalyticsRows, IndexSchema, RawQuery, SearchError, SearchHits, SearchRequest,
};
use serde_json::Value;
use std::future::Future;

/// 引擎能力声明，调用方据此决定是否提供相关度排序、原生 SQL、批量大小或提示降级。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngineCapabilities {
    /// 未指定排序时按相关度返回。
    pub relevance: bool,
    /// 按词匹配；为 false 时是子串匹配，没有分词与词干。
    pub full_text: bool,
    pub filters: bool,
    /// 引擎按调用方给的版本号拒绝乱序旧写入；为 false 时同步方要自己保证写入顺序。
    pub external_versions: bool,
    /// 开放 `AnalyticsEngine::raw`。
    pub raw_sql: bool,
    /// 单次 `upsert_batch` 的文档数与序列化字节数上限，同步方据此切分批次。
    pub max_batch_docs: u32,
    pub max_batch_bytes: u64,
}

pub trait Engine: Send + Sync + 'static {
    fn capabilities(&self) -> EngineCapabilities;
}

/// 检索面：返回有序 key，由 `hydrate` 回表取业务行。
pub trait SearchEngine: Engine {
    fn search(
        &self,
        schema: &IndexSchema,
        request: &SearchRequest,
    ) -> impl Future<Output = Result<SearchHits, SearchError>> + Send;
}

/// 分析面：不回表，直接返回聚合结果行。
pub trait AnalyticsEngine: Engine {
    fn analyze(
        &self,
        query: &AnalyticsQuery,
    ) -> impl Future<Output = Result<AnalyticsRows, SearchError>> + Send;

    /// 原生只读 SQL。租户条件完全由调用方写进 SQL，框架不追加 scope。
    fn raw(
        &self,
        _query: &RawQuery,
    ) -> impl Future<Output = Result<AnalyticsRows, SearchError>> + Send {
        std::future::ready(Err(SearchError::unsupported("raw SQL")))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum IndexOperation {
    Upsert {
        key: String,
        version: u64,
        document: Value,
    },
    Delete {
        key: String,
        version: u64,
    },
}

/// 单条写入的结果。`Ignored` 表示版本不高于已存版本而被丢弃，不是错误。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OperationOutcome {
    Applied,
    Ignored,
    Retryable(String),
    Failed(String),
    /// 引擎因过载暂时拒绝这一条，与文档内容无关；同步方按不可达退避，不计尝试次数。
    Unavailable,
}

/// 可写索引，只由需要从业务库同步数据的引擎实现；只读引擎不实现它，
/// `Search::sync` 等写入 API 因 trait bound 在编译期拒绝只读引擎。
/// `version` 由调用方单调分配：同一 key 上不高于已存版本的 upsert 与 delete 都被忽略。
pub trait IndexWriter: SearchEngine {
    fn ensure_index(
        &self,
        schema: &IndexSchema,
    ) -> impl Future<Output = Result<(), SearchError>> + Send;

    fn upsert(
        &self,
        index: &str,
        key: &str,
        version: u64,
        document: Value,
    ) -> impl Future<Output = Result<OperationOutcome, SearchError>> + Send;

    fn delete(
        &self,
        index: &str,
        key: &str,
        version: u64,
    ) -> impl Future<Output = Result<OperationOutcome, SearchError>> + Send;

    /// 结果与 `ops` 一一对应。整批无法提交（例如引擎不可达）时返回 `Err`；
    /// 默认实现逐条调用，有原生 bulk API 的引擎应覆盖它。
    fn upsert_batch(
        &self,
        index: &str,
        ops: Vec<IndexOperation>,
    ) -> impl Future<Output = Result<Vec<OperationOutcome>, SearchError>> + Send {
        async move {
            let mut outcomes = Vec::with_capacity(ops.len());
            for op in ops {
                let result = match op {
                    IndexOperation::Upsert {
                        key,
                        version,
                        document,
                    } => self.upsert(index, &key, version, document).await,
                    IndexOperation::Delete { key, version } => {
                        self.delete(index, &key, version).await
                    }
                };
                outcomes.push(match result {
                    Ok(outcome) => outcome,
                    Err(SearchError::Unavailable) => return Err(SearchError::Unavailable),
                    Err(error) => OperationOutcome::Failed(error.to_string()),
                });
            }
            Ok(outcomes)
        }
    }

    /// 把别名原子地指向 `physical`，返回持有被换下数据的名字：改指向的引擎返回此前指向的物理索引，
    /// 别名原本是同名物理索引时返回该名字，别名已指向 `physical` 时返回 `None`；互换内容的引擎返回 `physical`。
    /// 不支持别名的引擎返回 `Unsupported`，`SyncRelay::reindex` 据此拒绝重建。
    fn swap_alias(
        &self,
        _alias: &str,
        _physical: &str,
    ) -> impl Future<Output = Result<Option<String>, SearchError>> + Send {
        std::future::ready(Err(SearchError::unsupported("alias swap")))
    }

    /// 别名当前服务的物理索引；别名名本身是具体索引时返回该名字，两者都不存在时返回 `None`。
    /// 改指向的引擎必须实现，重建据此在切换前持久化旧索引名；互换内容的引擎保持 `Unsupported`。
    fn alias_target(
        &self,
        _alias: &str,
    ) -> impl Future<Output = Result<Option<String>, SearchError>> + Send {
        std::future::ready(Err(SearchError::unsupported("alias target")))
    }

    /// 删除物理索引，不解析别名；索引不存在时成功。
    fn drop_index(&self, _index: &str) -> impl Future<Output = Result<(), SearchError>> + Send {
        std::future::ready(Err(SearchError::unsupported("drop index")))
    }

    /// 让此前的写入对后续 search 可见。
    fn flush(&self, index: &str) -> impl Future<Output = Result<(), SearchError>> + Send;
}
