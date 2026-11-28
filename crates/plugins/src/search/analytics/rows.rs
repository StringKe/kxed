use super::query::DEFAULT_ANALYTICS_ROWS;
use crate::search::{AnalyticsQuery, FilterValue};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnRole {
    Dimension,
    Metric,
    /// 原生 SQL 的结果列，框架不知道它是维度还是指标。
    Raw,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnMeta {
    pub name: String,
    pub role: ColumnRole,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AnalyticsRows {
    pub columns: Vec<ColumnMeta>,
    pub rows: Vec<Vec<Value>>,
    /// 结果多于 limit 时只返回前 limit 行并置为 true。
    pub truncated: bool,
}

impl AnalyticsRows {
    pub(crate) fn columns_of(query: &AnalyticsQuery) -> Vec<ColumnMeta> {
        let dimensions = query.dimensions().iter().map(|dimension| ColumnMeta {
            name: dimension.column_name(),
            role: ColumnRole::Dimension,
        });
        let metrics = query.metrics().iter().map(|metric| ColumnMeta {
            name: metric.column_name(),
            role: ColumnRole::Metric,
        });
        dimensions.chain(metrics).collect()
    }

    /// 按列名取值，便于断言与渲染；不存在的行或列返回 `None`。
    pub fn value(&self, row: usize, column: &str) -> Option<&Value> {
        let index = self.columns.iter().position(|meta| meta.name == column)?;
        self.rows.get(row)?.get(index)
    }
}

/// 原生只读 SQL。占位符用目标方言的写法（PostgreSQL `$1`，MySQL、TiDB、SQLite `?`）。
/// 框架不改写语句，只按 `limit` 截断已取回的行；需要限制扫描量时在 SQL 里写 LIMIT。
#[derive(Clone, Debug, PartialEq)]
pub struct RawQuery {
    sql: String,
    params: Vec<FilterValue>,
    limit: Option<u32>,
}

impl RawQuery {
    pub fn new(sql: impl Into<String>) -> Self {
        Self {
            sql: sql.into(),
            params: Vec::new(),
            limit: None,
        }
    }

    pub fn bind(mut self, value: impl Into<FilterValue>) -> Self {
        self.params.push(value.into());
        self
    }

    pub fn limit(mut self, limit: u32) -> Self {
        self.limit = Some(limit);
        self
    }

    pub fn sql(&self) -> &str {
        &self.sql
    }

    pub fn params(&self) -> &[FilterValue] {
        &self.params
    }

    pub fn row_limit(&self) -> u32 {
        self.limit.unwrap_or(DEFAULT_ANALYTICS_ROWS)
    }

    pub(crate) fn with_default_limit(mut self, limit: u32) -> Self {
        self.limit.get_or_insert(limit);
        self
    }
}
