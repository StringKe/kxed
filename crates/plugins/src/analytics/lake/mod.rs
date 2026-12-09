//! TiDB Cloud Lake 上的只读检索与分析引擎。业务数据留在 TiDB，由用户自己的管道导入 Lake；本引擎只实现 `SearchEngine` 与 `AnalyticsEngine`，没有 `IndexWriter`，写入 API 在编译期不可用。

mod analytics;
mod client;
mod config;
mod decode;
mod dsn;
pub(crate) mod literal;
mod sql;

pub use config::{LakeConfig, TextMatchSetting};

use crate::seaorm::SqlDialect;
use crate::analytics::guard::read_only_statement;
use crate::analytics::{
    AnalyticsEngine, AnalyticsQuery, AnalyticsRows, ColumnMeta, ColumnRole, Dimension, RawQuery,
    MAX_ANALYTICS_ROWS,
};
use crate::search::{
    Engine, EngineCapabilities, IndexSchema, SearchEngine, SearchError, SearchHits, SearchRequest,
    Total, MAX_LIMIT,
};
use client::LakeClient;
use serde_json::Value;
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub const DEFAULT_LAKE_QUERY_TIMEOUT: Duration = Duration::from_secs(30);
pub const MAX_LAKE_QUERY_TIMEOUT: Duration = Duration::from_secs(300);

/// 文本条件的执行方式。`InvertedIndex` 要求可搜索列建有倒排索引（`CREATE INVERTED INDEX`），用 `MATCH` 匹配全部词并按 `SCORE()` 排相关度；`Substring` 不依赖索引，是无相关度的子串匹配。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextMatch {
    InvertedIndex,
    Substring,
}

/// 索引对应的 Lake 表；未映射的索引使用 `IndexSchema::table()` 与连接串里的默认 database。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LakeTable {
    database: Option<String>,
    table: String,
}

impl LakeTable {
    pub fn new(table: impl Into<String>) -> Self {
        Self {
            database: None,
            table: table.into(),
        }
    }

    pub fn in_database(database: impl Into<String>, table: impl Into<String>) -> Self {
        Self {
            database: Some(database.into()),
            table: table.into(),
        }
    }
}

pub struct LakeEngine {
    client: LakeClient,
    text_match: TextMatch,
    timeout: Duration,
    tables: HashMap<String, LakeTable>,
}

impl LakeEngine {
    /// 解析 `lake://user:password@host:443/database?warehouse=name` 并建立 HTTP 客户端，不发网络请求；另支持 `role`、`tenant`、`access_token`（Bearer）与 `sslmode=disable`。
    pub fn new(dsn: &str) -> Result<Self, SearchError> {
        let endpoint = dsn::parse(dsn)?;
        Ok(Self {
            client: LakeClient::new(endpoint, DEFAULT_LAKE_QUERY_TIMEOUT)?,
            text_match: TextMatch::InvertedIndex,
            timeout: DEFAULT_LAKE_QUERY_TIMEOUT,
            tables: HashMap::new(),
        })
    }

    /// 覆盖提交与全部翻页的总时长，同时作为服务端 `max_execute_time_in_seconds`；取值收敛到 1 到 300 秒。
    pub fn with_query_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout.clamp(Duration::from_secs(1), MAX_LAKE_QUERY_TIMEOUT);
        self.client.set_timeout(self.timeout);
        self
    }

    pub fn with_text_match(mut self, text_match: TextMatch) -> Self {
        self.text_match = text_match;
        self
    }

    pub fn with_table(mut self, index: impl Into<String>, table: LakeTable) -> Self {
        self.tables.insert(index.into(), table);
        self
    }

    pub fn text_match(&self) -> TextMatch {
        self.text_match
    }

    fn source(&self, schema: &IndexSchema) -> Result<String, SearchError> {
        match self.tables.get(schema.index()) {
            Some(mapped) => sql::from(mapped.database.as_deref(), &mapped.table),
            None => sql::from(None, schema.table()),
        }
    }

    async fn total(&self, sql: &str) -> Result<u64, SearchError> {
        let result = self.client.query(sql, 1, self.timeout).await?;
        result
            .rows
            .first()
            .and_then(|row| row.first())
            .and_then(|cell| cell.as_deref())
            .and_then(|cell| cell.parse::<u64>().ok())
            .ok_or_else(|| SearchError::Engine("lake count returned no number".to_owned()))
    }
}

impl Engine for LakeEngine {
    fn capabilities(&self) -> EngineCapabilities {
        let indexed = self.text_match == TextMatch::InvertedIndex;
        EngineCapabilities {
            relevance: indexed,
            full_text: indexed,
            filters: true,
            // 数据由用户管道写入，没有本引擎可以校验的写入版本。
            external_versions: false,
            raw_sql: true,
            max_batch_docs: 0,
            max_batch_bytes: 0,
        }
    }
}

impl SearchEngine for LakeEngine {
    async fn search(
        &self,
        schema: &IndexSchema,
        request: &SearchRequest,
    ) -> Result<SearchHits, SearchError> {
        let started = Instant::now();
        request.validate(schema, MAX_LIMIT)?;
        let source = self.source(schema)?;
        let statements = sql::search(&source, self.text_match, schema, request)?;
        let limit = request.limit() as usize;
        let result = self
            .client
            .query(&statements.page, limit, self.timeout)
            .await?;
        let keys = result
            .rows
            .into_iter()
            .map(|mut row| row.first_mut().and_then(Option::take).ok_or_else(null_key))
            .collect::<Result<Vec<_>, _>>()?;
        let total = if request.offset() == 0 && keys.len() < limit {
            keys.len() as u64
        } else {
            self.total(&statements.count).await?
        };
        Ok(SearchHits {
            keys,
            total: Total::Exact(total),
            took: started.elapsed(),
        })
    }
}

impl AnalyticsEngine for LakeEngine {
    async fn analyze(&self, query: &AnalyticsQuery) -> Result<AnalyticsRows, SearchError> {
        query.validate(MAX_ANALYTICS_ROWS)?;
        let source = self.source(query.source())?;
        let statement = analytics::build(&source, query)?;
        let limit = query.row_limit() as usize;
        let result = self
            .client
            .query(&statement, limit + 1, self.timeout)
            .await?;
        let buckets: Vec<bool> = query
            .dimensions()
            .iter()
            .map(|dimension| matches!(dimension, Dimension::TimeBucket { .. }))
            .collect();
        let columns = AnalyticsRows::columns_of(query);
        let mut rows = decode_rows(&result, columns.len())?;
        for row in &mut rows {
            for (cell, bucket) in row.iter_mut().zip(&buckets) {
                if *bucket {
                    *cell = decode::bucket(std::mem::take(cell));
                }
            }
        }
        let truncated = rows.len() > limit;
        rows.truncate(limit);
        Ok(AnalyticsRows {
            columns,
            rows,
            truncated,
        })
    }

    /// 词法只读检查之后在 Lake 上执行；Lake 没有会话级只读开关，连接串应使用只读角色（`role=`）。
    async fn raw(&self, query: &RawQuery) -> Result<AnalyticsRows, SearchError> {
        let limit = query.row_limit();
        if limit == 0 || limit > MAX_ANALYTICS_ROWS {
            return Err(SearchError::invalid(format!(
                "raw limit must be between 1 and {MAX_ANALYTICS_ROWS}"
            )));
        }
        let statement = read_only_statement(query.sql(), SqlDialect::Postgres)?;
        let statement = literal::bind(statement, query.params())?;
        let limit = limit as usize;
        let result = self
            .client
            .query(&statement, limit + 1, self.timeout)
            .await?;
        let mut rows = decode_rows(&result, result.columns.len())?;
        let truncated = rows.len() > limit;
        rows.truncate(limit);
        let columns = result
            .columns
            .iter()
            .map(|column| ColumnMeta {
                name: column.name.clone(),
                role: ColumnRole::Raw,
            })
            .collect();
        Ok(AnalyticsRows {
            columns,
            rows,
            truncated,
        })
    }
}

fn null_key() -> SearchError {
    SearchError::Engine("lake returned a null search key".to_owned())
}

/// 列数与预期不一致说明服务端返回的结果不是本次生成的语句，按引擎错误处理。
fn decode_rows(result: &client::ResultSet, width: usize) -> Result<Vec<Vec<Value>>, SearchError> {
    if !result.rows.is_empty() && result.columns.len() != width {
        return Err(SearchError::Engine(
            "lake returned an unexpected column count".to_owned(),
        ));
    }
    result
        .rows
        .iter()
        .map(|row| {
            if row.len() != width {
                return Err(SearchError::Engine("lake returned a ragged row".to_owned()));
            }
            Ok(row
                .iter()
                .zip(&result.columns)
                .map(|(cell, column)| decode::cell(&column.data_type, cell.as_deref()))
                .collect())
        })
        .collect()
}
