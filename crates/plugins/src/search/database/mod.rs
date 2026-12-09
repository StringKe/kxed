//! 直接在业务库上检索与分析的引擎。检索的"索引"就是业务表本身，所以写入 API 是 no-op：应用照常调用 `Search::sync`，切换到外部引擎只改配置，不改业务代码。

#[cfg(feature = "analytics")]
mod analytics;
#[cfg(feature = "analytics")]
mod decode;
#[cfg(feature = "analytics")]
mod raw;
mod sql;
mod tidb_fts;
mod version;

#[cfg(feature = "analytics")]
use crate::analytics::{
    AnalyticsEngine, AnalyticsQuery, AnalyticsRows, RawQuery, MAX_ANALYTICS_ROWS,
};
use crate::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection};
use crate::seaorm::SqlDialect;
use crate::search::{
    Engine, EngineCapabilities, IndexSchema, IndexWriter, OperationOutcome, SearchEngine,
    SearchError, SearchHits, SearchRequest, Total, MAX_LIMIT,
};
use serde_json::Value;
use sql::{KEY_ALIAS, TOTAL_ALIAS};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

pub const DEFAULT_TEXT_SEARCH_CONFIG: &str = "simple";

/// PostgreSQL 与 MySQL 走各自的全文检索；TiDB 按索引探测 `fts_match_word`，不支持时与 SQLite 一样退化为 `LIKE` 子串匹配且没有相关度，由 `capabilities()` 如实声明。分析查询可以指向单独的连接。
pub struct DatabaseEngine {
    db: Arc<DatabaseConnection>,
    dialect: SqlDialect,
    text_search_config: String,
    analytics: Option<AnalyticsTarget>,
    full_text: tidb_fts::FullTextProbes,
}

/// 分析连接可能在启动时不可达，方言在第一次分析调用时探测并缓存。
#[cfg_attr(not(feature = "analytics"), allow(dead_code))]
struct AnalyticsTarget {
    db: Arc<DatabaseConnection>,
    dialect: OnceLock<SqlDialect>,
}

impl DatabaseEngine {
    pub fn new(db: Arc<DatabaseConnection>, dialect: SqlDialect) -> Self {
        Self {
            db,
            dialect,
            text_search_config: DEFAULT_TEXT_SEARCH_CONFIG.to_owned(),
            analytics: None,
            full_text: tidb_fts::FullTextProbes::default(),
        }
    }

    /// TiDB 只有部分云部署支持全文索引，按索引探测并缓存。
    pub async fn is_full_text_available(&self, schema: &IndexSchema) -> Result<bool, SearchError> {
        match self.dialect {
            SqlDialect::Postgres | SqlDialect::MySql => Ok(true),
            SqlDialect::TiDb => self.full_text.available(&self.db, schema).await,
            SqlDialect::Sqlite => Ok(false),
        }
    }

    pub async fn detect(db: Arc<DatabaseConnection>) -> Result<Self, SearchError> {
        let dialect = crate::seaorm::dialect(&*db)
            .await
            .map_err(|error| SearchError::database("search dialect detection", &error))?;
        version::ensure_floor(&db, dialect).await?;
        Ok(Self::new(db, dialect))
    }

    /// PostgreSQL `to_tsvector` 与 `plainto_tsquery` 使用的配置名，其他方言忽略。
    pub fn with_text_search_config(mut self, config: impl Into<String>) -> Self {
        self.text_search_config = config.into();
        self
    }

    /// 分析查询与原生 SQL 改走这条连接；检索与回表仍用业务连接。
    pub fn with_analytics_connection(mut self, db: Arc<DatabaseConnection>) -> Self {
        self.analytics = Some(AnalyticsTarget {
            db,
            dialect: OnceLock::new(),
        });
        self
    }

    pub fn dialect(&self) -> SqlDialect {
        self.dialect
    }

    #[cfg(feature = "analytics")]
    async fn analytics_target(&self) -> Result<(Arc<DatabaseConnection>, SqlDialect), SearchError> {
        let Some(target) = &self.analytics else {
            return Ok((self.db.clone(), self.dialect));
        };
        if let Some(dialect) = target.dialect.get() {
            return Ok((target.db.clone(), *dialect));
        }
        let dialect = crate::seaorm::dialect(&*target.db)
            .await
            .map_err(|error| SearchError::database("analytics dialect detection", &error))?;
        Ok((target.db.clone(), *target.dialect.get_or_init(|| dialect)))
    }

    async fn run_search(
        &self,
        schema: &IndexSchema,
        request: &SearchRequest,
    ) -> Result<SearchHits, SearchError> {
        let started = Instant::now();
        request.validate(schema, MAX_LIMIT)?;
        let tidb_full_text = self.dialect == SqlDialect::TiDb
            && !request.query_text().is_empty()
            && self.is_full_text_available(schema).await?;
        let statements = sql::build(
            self.dialect,
            &self.text_search_config,
            tidb_full_text,
            schema,
            request,
        )?;
        let rows = self
            .db
            .query_all(&statements.page)
            .await
            .map_err(|error| SearchError::database("search query", &error))?;
        let keys = rows
            .iter()
            .map(|row| row.try_get::<String>("", KEY_ALIAS))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| SearchError::database("search key decoding", &error))?;
        let short_first_page = request.offset() == 0 && keys.len() < request.limit() as usize;
        let total = if short_first_page {
            keys.len() as u64
        } else {
            let row = self
                .db
                .query_one(&statements.count)
                .await
                .map_err(|error| SearchError::database("search count", &error))?
                .ok_or_else(|| SearchError::Engine("search count returned no row".to_owned()))?;
            let total = row
                .try_get::<i64>("", TOTAL_ALIAS)
                .map_err(|error| SearchError::database("search count decoding", &error))?;
            u64::try_from(total).unwrap_or_default()
        };
        Ok(SearchHits {
            keys,
            total: Total::Exact(total),
            took: started.elapsed(),
        })
    }

    #[cfg(feature = "analytics")]
    async fn run_analytics(&self, query: &AnalyticsQuery) -> Result<AnalyticsRows, SearchError> {
        query.validate(MAX_ANALYTICS_ROWS)?;
        let (db, dialect) = self.analytics_target().await?;
        let statement = analytics::build(dialect, query);
        let rows = db
            .query_all(&statement)
            .await
            .map_err(|error| SearchError::database("analytics query", &error))?;
        let kinds = analytics::cell_kinds(query);
        let mut values = rows
            .iter()
            .map(|row| {
                kinds
                    .iter()
                    .map(|(column, kind)| decode::cell(row, column, *kind))
                    .collect::<Result<Vec<_>, _>>()
            })
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| SearchError::database("analytics row decoding", &error))?;
        let limit = query.row_limit() as usize;
        let truncated = values.len() > limit;
        values.truncate(limit);
        Ok(AnalyticsRows {
            columns: AnalyticsRows::columns_of(query),
            rows: values,
            truncated,
        })
    }
}

impl Engine for DatabaseEngine {
    fn capabilities(&self) -> EngineCapabilities {
        let full_text = match self.dialect {
            SqlDialect::Postgres | SqlDialect::MySql => true,
            SqlDialect::TiDb => self.full_text.all_available(),
            SqlDialect::Sqlite => false,
        };
        EngineCapabilities {
            relevance: full_text,
            full_text,
            filters: true,
            // 读的就是业务表的当前行，不存在旧文档覆盖新文档的乱序窗口。
            external_versions: true,
            raw_sql: true,
            max_batch_docs: u32::MAX,
            max_batch_bytes: u64::MAX,
        }
    }
}

impl SearchEngine for DatabaseEngine {
    async fn search(
        &self,
        schema: &IndexSchema,
        request: &SearchRequest,
    ) -> Result<SearchHits, SearchError> {
        self.run_search(schema, request).await
    }
}

#[cfg(feature = "analytics")]
impl AnalyticsEngine for DatabaseEngine {
    async fn analyze(&self, query: &AnalyticsQuery) -> Result<AnalyticsRows, SearchError> {
        self.run_analytics(query).await
    }

    async fn raw(&self, query: &RawQuery) -> Result<AnalyticsRows, SearchError> {
        let (db, dialect) = self.analytics_target().await?;
        raw::execute(db, dialect, query).await
    }
}

impl IndexWriter for DatabaseEngine {
    async fn ensure_index(&self, _schema: &IndexSchema) -> Result<(), SearchError> {
        Ok(())
    }

    async fn upsert(
        &self,
        _index: &str,
        _key: &str,
        _version: u64,
        _document: Value,
    ) -> Result<OperationOutcome, SearchError> {
        Ok(OperationOutcome::Applied)
    }

    async fn delete(
        &self,
        _index: &str,
        _key: &str,
        _version: u64,
    ) -> Result<OperationOutcome, SearchError> {
        Ok(OperationOutcome::Applied)
    }

    async fn flush(&self, _index: &str) -> Result<(), SearchError> {
        Ok(())
    }
}
