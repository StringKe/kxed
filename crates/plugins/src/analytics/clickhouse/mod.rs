//! ClickHouse 引擎：经 HTTP 接口检索、分析与版本化写入。表是 `ReplacingMergeTree(_version, _deleted)`，读取一律带 `FINAL` 取每个 key 的最高版本；设计与取舍见 crate README 的 ClickHouse 一节。

mod admin;
mod analytics;
mod client;
mod columns;
mod config;
mod filter;
mod search;
mod write;

pub use config::ClickHouseConfig;

use crate::analytics::{AnalyticsEngine, AnalyticsQuery, AnalyticsRows, RawQuery};
use crate::search::http::{Auth, HttpClient};
use crate::search::{
    Engine, EngineCapabilities, IndexOperation, IndexSchema, IndexWriter, OperationOutcome,
    SearchEngine, SearchError, SearchHits, SearchRequest,
};
use client::{Failure, Params, Rows};
use columns::{ident, Column};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::Duration;

pub const DEFAULT_MAX_BATCH_DOCS: u32 = 10_000;
pub const DEFAULT_MAX_BATCH_BYTES: u64 = 32 * 1024 * 1024;
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

/// 连接参数。`url` 里的 `user:password` 与 `user`/`password` 二选一，都以 Basic 认证头发送。
#[derive(Clone)]
pub struct ClickHouseOptions {
    pub url: String,
    pub user: Option<String>,
    pub password: Option<String>,
    /// 必须是 Atomic 引擎的数据库，`swap_alias` 依赖 `EXCHANGE TABLES`。
    pub database: String,
    /// 物理表名为 `table_prefix + index`，用于多个应用或测试共用一个数据库。
    pub table_prefix: String,
    pub timeout: Duration,
    pub max_batch_docs: u32,
    pub max_batch_bytes: u64,
    /// 开启后写入走服务端异步插入并等待落盘确认，适合大量小批次。
    pub async_insert: bool,
}

impl ClickHouseOptions {
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            user: None,
            password: None,
            database: "default".to_owned(),
            table_prefix: String::new(),
            timeout: DEFAULT_TIMEOUT,
            max_batch_docs: DEFAULT_MAX_BATCH_DOCS,
            max_batch_bytes: DEFAULT_MAX_BATCH_BYTES,
            async_insert: false,
        }
    }
}

pub struct ClickHouseEngine {
    http: HttpClient,
    database: String,
    prefix: String,
    max_batch_docs: u32,
    max_batch_bytes: u64,
    async_insert: bool,
    timeout: Duration,
    /// 与客户端超时一致的服务端执行上限，避免客户端超时后查询继续消耗服务端算力。
    max_execution_secs: u64,
    /// 写入按列类型规整文档；其他进程建的表在首次写入时从 `system.columns` 读回。
    columns: RwLock<HashMap<String, Arc<Vec<Column>>>>,
}

impl ClickHouseEngine {
    /// 只校验参数，不建连；ClickHouse 不可达时各调用返回 `SearchError::Unavailable`。
    pub fn new(options: ClickHouseOptions) -> Result<Self, SearchError> {
        ident(&options.database)?;
        if !options.table_prefix.is_empty() {
            ident(&options.table_prefix)?;
        }
        if options.max_batch_docs == 0 || options.max_batch_bytes == 0 {
            return Err(SearchError::invalid(
                "clickhouse batch limits must be positive",
            ));
        }
        let auth = options.user.map(|user| Auth::Basic {
            user,
            password: options.password.unwrap_or_default(),
        });
        let http = HttpClient::new("clickhouse", &options.url, auth, options.timeout)?;
        let max_execution_secs = options.timeout.as_secs_f64().ceil().max(1.0) as u64;
        Ok(Self {
            http,
            database: options.database,
            prefix: options.table_prefix,
            max_batch_docs: options.max_batch_docs,
            max_batch_bytes: options.max_batch_bytes,
            async_insert: options.async_insert,
            timeout: options.timeout,
            max_execution_secs,
            columns: RwLock::new(HashMap::new()),
        })
    }

    fn physical(&self, index: &str) -> Result<String, SearchError> {
        let name = format!("{}{index}", self.prefix);
        ident(&name)?;
        Ok(name)
    }

    /// 带数据库限定且加引号的表名。
    fn table(&self, index: &str) -> Result<String, SearchError> {
        Ok(format!(
            "{}.{}",
            ident(&self.database)?,
            ident(&self.physical(index)?)?
        ))
    }

    async fn send(
        &self,
        pairs: Vec<(String, String)>,
        body: String,
        operation: &'static str,
    ) -> Result<String, Failure> {
        // 设置按顺序生效，排在 `readonly=1` 之前；异常不写进 JSON 正文，途中失败的截断结果才会解析失败而不是按成功返回。
        let mut settings = vec![
            (
                "max_execution_time".to_owned(),
                self.max_execution_secs.to_string(),
            ),
            (
                "http_write_exception_in_output_format".to_owned(),
                "0".to_owned(),
            ),
        ];
        settings.extend(pairs);
        client::send(&self.http, settings, body, operation).await
    }

    /// 本引擎生成的查询；去重后的条件不能被挪到 `FINAL` 之前。只读查询在客户端断开时由服务端取消，该设置只对 `readonly > 0` 的查询生效，`readonly=2` 仍允许同一请求携带其他设置。
    async fn select(
        &self,
        index: &str,
        sql: String,
        params: Params,
        operation: &'static str,
    ) -> Result<Rows, SearchError> {
        let mut pairs = read_only_settings("2");
        pairs.extend(params.into_pairs());
        pairs.push(("optimize_move_to_prewhere_if_final".into(), "0".into()));
        let text = self
            .send(pairs, format!("{sql}\nFORMAT JSONCompact"), operation)
            .await
            .map_err(|failure| missing_index(failure, index))?;
        client::decode(&text, operation)
    }

    /// DDL 与维护语句，回包正文为空。
    async fn execute(&self, sql: String, operation: &'static str) -> Result<(), Failure> {
        self.send(Vec::new(), sql, operation).await.map(|_| ())
    }
}

fn read_only_settings(readonly: &str) -> Vec<(String, String)> {
    vec![
        (
            "cancel_http_readonly_queries_on_client_close".to_owned(),
            "1".to_owned(),
        ),
        ("readonly".to_owned(), readonly.to_owned()),
    ]
}

/// 未知表说明索引还没有建，与内存引擎一样按调用方错误返回。
fn missing_index(failure: Failure, index: &str) -> SearchError {
    match failure {
        Failure::Rejected(Some(client::UNKNOWN_TABLE), _) => no_index(index),
        other => other.into(),
    }
}

fn no_index(index: &str) -> SearchError {
    SearchError::invalid(format!(
        "index {index} does not exist; call ensure_index first"
    ))
}

impl Engine for ClickHouseEngine {
    fn capabilities(&self) -> EngineCapabilities {
        EngineCapabilities {
            relevance: false,
            full_text: false,
            filters: true,
            // ReplacingMergeTree 在后台合并与 FINAL 查询时保留最高 `_version`，乱序到达的低版本记录自动失效。
            external_versions: true,
            raw_sql: true,
            max_batch_docs: self.max_batch_docs,
            max_batch_bytes: self.max_batch_bytes,
        }
    }
}

impl SearchEngine for ClickHouseEngine {
    async fn search(
        &self,
        schema: &IndexSchema,
        request: &SearchRequest,
    ) -> Result<SearchHits, SearchError> {
        self.run_search(schema, request).await
    }
}

impl AnalyticsEngine for ClickHouseEngine {
    async fn analyze(&self, query: &AnalyticsQuery) -> Result<AnalyticsRows, SearchError> {
        self.run_analytics(query).await
    }

    async fn raw(&self, query: &RawQuery) -> Result<AnalyticsRows, SearchError> {
        self.run_raw(query).await
    }
}

impl IndexWriter for ClickHouseEngine {
    async fn ensure_index(&self, schema: &IndexSchema) -> Result<(), SearchError> {
        self.create_index(schema).await
    }

    async fn upsert(
        &self,
        index: &str,
        key: &str,
        version: u64,
        document: Value,
    ) -> Result<OperationOutcome, SearchError> {
        if !document.is_object() {
            return Err(SearchError::invalid("a document must be a JSON object"));
        }
        let op = IndexOperation::Upsert {
            key: key.to_owned(),
            version,
            document,
        };
        self.single(index, op).await
    }

    async fn delete(
        &self,
        index: &str,
        key: &str,
        version: u64,
    ) -> Result<OperationOutcome, SearchError> {
        let op = IndexOperation::Delete {
            key: key.to_owned(),
            version,
        };
        self.single(index, op).await
    }

    /// 列信息、版本预查与 INSERT 合计以 `timeout` 为界，与同步配置校验的单次写入期限一致。
    async fn upsert_batch(
        &self,
        index: &str,
        ops: Vec<IndexOperation>,
    ) -> Result<Vec<OperationOutcome>, SearchError> {
        let count = ops.len();
        let written = tokio::time::timeout(self.timeout, self.write(index, ops)).await;
        match written.unwrap_or(Err(SearchError::Unavailable)) {
            Ok(outcomes) => Ok(outcomes),
            Err(SearchError::Unavailable) => Err(SearchError::Unavailable),
            Err(error) => Ok(vec![OperationOutcome::Failed(error.to_string()); count]),
        }
    }

    /// 插入同步落盘，返回后即对 `FINAL` 读取可见；这里只确认表存在。
    async fn flush(&self, index: &str) -> Result<(), SearchError> {
        self.require_table(index).await
    }

    async fn swap_alias(&self, alias: &str, physical: &str) -> Result<Option<String>, SearchError> {
        self.exchange(alias, physical).await
    }

    async fn drop_index(&self, index: &str) -> Result<(), SearchError> {
        self.drop_table(index).await
    }
}

impl ClickHouseEngine {
    async fn single(
        &self,
        index: &str,
        op: IndexOperation,
    ) -> Result<OperationOutcome, SearchError> {
        let mut outcomes = self.write(index, vec![op]).await?;
        outcomes
            .pop()
            .ok_or_else(|| SearchError::Engine("clickhouse write returned no outcome".to_owned()))
    }
}
