use crate::search::request::check_filters;
use crate::search::{Filter, IndexSchema, Scope, SearchError, SortOrder};
use std::collections::HashSet;

/// 分析结果行数的默认上限与硬上限；插件配置的 `analytics.max_rows` 介于两者之间。
pub const DEFAULT_ANALYTICS_ROWS: u32 = 10_000;
pub const MAX_ANALYTICS_ROWS: u32 = 100_000;

/// 时间分桶一律按 UTC 计算，`Week` 从周一开始。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Interval {
    Minute,
    Hour,
    Day,
    Week,
    Month,
}

impl Interval {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Minute => "minute",
            Self::Hour => "hour",
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Dimension {
    Field(String),
    /// 输出为桶起点的 RFC 3339 UTC 文本，例如 `2026-09-28T00:00:00Z`。
    TimeBucket {
        field: String,
        interval: Interval,
    },
}

impl Dimension {
    pub fn field(name: impl Into<String>) -> Self {
        Self::Field(name.into())
    }

    pub fn time(field: impl Into<String>, interval: Interval) -> Self {
        Self::TimeBucket {
            field: field.into(),
            interval,
        }
    }

    pub fn source_field(&self) -> &str {
        match self {
            Self::Field(field) | Self::TimeBucket { field, .. } => field,
        }
    }

    pub fn column_name(&self) -> String {
        match self {
            Self::Field(field) => field.clone(),
            Self::TimeBucket { field, interval } => format!("{field}_{}", interval.as_str()),
        }
    }
}

/// `Sum`、`Avg`、`Min`、`Max` 只作用于数值字段，结果是浮点数；空集合上为 null。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Metric {
    Count,
    CountDistinct(String),
    Sum(String),
    Avg(String),
    Min(String),
    Max(String),
}

impl Metric {
    pub fn source_field(&self) -> Option<&str> {
        match self {
            Self::Count => None,
            Self::CountDistinct(field)
            | Self::Sum(field)
            | Self::Avg(field)
            | Self::Min(field)
            | Self::Max(field) => Some(field),
        }
    }

    pub fn column_name(&self) -> String {
        match self {
            Self::Count => "count".to_owned(),
            Self::CountDistinct(field) => format!("count_distinct_{field}"),
            Self::Sum(field) => format!("sum_{field}"),
            Self::Avg(field) => format!("avg_{field}"),
            Self::Min(field) => format!("min_{field}"),
            Self::Max(field) => format!("max_{field}"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Comparison {
    Eq,
    Gt,
    Gte,
    Lt,
    Lte,
}

/// 作用于已选指标的分组过滤，多个条件按 AND 组合。
#[derive(Clone, Debug, PartialEq)]
pub struct Having {
    pub metric: Metric,
    pub comparison: Comparison,
    pub value: f64,
}

/// 按输出列名排序，列名来自 `Dimension::column_name` 或 `Metric::column_name`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnalyticsOrder {
    pub column: String,
    pub order: SortOrder,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AnalyticsQuery {
    source: IndexSchema,
    scope: Scope,
    filters: Vec<Filter>,
    group_by: Vec<Dimension>,
    metrics: Vec<Metric>,
    having: Vec<Having>,
    order_by: Vec<AnalyticsOrder>,
    limit: Option<u32>,
}

impl AnalyticsQuery {
    pub fn new(source: IndexSchema, scope: Scope) -> Self {
        Self {
            source,
            scope,
            filters: Vec::new(),
            group_by: Vec::new(),
            metrics: Vec::new(),
            having: Vec::new(),
            order_by: Vec::new(),
            limit: None,
        }
    }

    pub fn filter(mut self, filter: Filter) -> Self {
        self.filters.push(filter);
        self
    }

    pub fn group_by(mut self, dimension: Dimension) -> Self {
        self.group_by.push(dimension);
        self
    }

    pub fn metric(mut self, metric: Metric) -> Self {
        self.metrics.push(metric);
        self
    }

    pub fn having(mut self, metric: Metric, comparison: Comparison, value: f64) -> Self {
        self.having.push(Having {
            metric,
            comparison,
            value,
        });
        self
    }

    pub fn order_by(mut self, column: impl Into<String>, order: SortOrder) -> Self {
        self.order_by.push(AnalyticsOrder {
            column: column.into(),
            order,
        });
        self
    }

    pub fn limit(mut self, limit: u32) -> Self {
        self.limit = Some(limit);
        self
    }

    pub fn source(&self) -> &IndexSchema {
        &self.source
    }

    pub fn scope(&self) -> &Scope {
        &self.scope
    }

    pub fn filters(&self) -> &[Filter] {
        &self.filters
    }

    pub fn all_filters(&self) -> impl Iterator<Item = &Filter> {
        self.scope.as_filters().iter().chain(self.filters.iter())
    }

    pub fn dimensions(&self) -> &[Dimension] {
        &self.group_by
    }

    pub fn metrics(&self) -> &[Metric] {
        &self.metrics
    }

    pub fn havings(&self) -> &[Having] {
        &self.having
    }

    pub fn orders(&self) -> &[AnalyticsOrder] {
        &self.order_by
    }

    pub fn row_limit(&self) -> u32 {
        self.limit.unwrap_or(DEFAULT_ANALYTICS_ROWS)
    }

    pub(crate) fn with_default_limit(mut self, limit: u32) -> Self {
        self.limit.get_or_insert(limit);
        self
    }

    /// 输出列名按维度在前、指标在后排列，与结果行的列顺序一致。
    pub fn column_names(&self) -> Vec<String> {
        self.group_by
            .iter()
            .map(Dimension::column_name)
            .chain(self.metrics.iter().map(Metric::column_name))
            .collect()
    }

    pub fn validate(&self, max_rows: u32) -> Result<(), SearchError> {
        let max_rows = max_rows.min(MAX_ANALYTICS_ROWS);
        let limit = self.row_limit();
        if limit == 0 || limit > max_rows {
            return Err(SearchError::invalid(format!(
                "analytics limit must be between 1 and {max_rows}"
            )));
        }
        check_filters(&self.source, &self.scope, &self.filters)?;
        if self.group_by.is_empty() && self.metrics.is_empty() {
            return Err(SearchError::invalid(
                "an analytics query needs at least one dimension or metric",
            ));
        }
        let fields = self
            .group_by
            .iter()
            .map(|dimension| Some(dimension.source_field()))
            .chain(self.metrics.iter().map(Metric::source_field));
        for field in fields.flatten() {
            if !self.source.is_aggregatable(field) {
                return Err(SearchError::invalid(format!(
                    "field {field} is not aggregatable"
                )));
            }
        }
        let columns = self.column_names();
        let mut unique = HashSet::with_capacity(columns.len());
        if let Some(duplicate) = columns.iter().find(|column| !unique.insert(*column)) {
            return Err(SearchError::invalid(format!(
                "output column {duplicate} appears more than once"
            )));
        }
        if let Some(having) = self
            .having
            .iter()
            .find(|h| !self.metrics.contains(&h.metric))
        {
            return Err(SearchError::invalid(format!(
                "having refers to metric {} that the query does not select",
                having.metric.column_name()
            )));
        }
        if let Some(order) = self.order_by.iter().find(|o| !columns.contains(&o.column)) {
            return Err(SearchError::invalid(format!(
                "order column {} is not an output column",
                order.column
            )));
        }
        Ok(())
    }
}
