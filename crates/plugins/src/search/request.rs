use crate::search::{IndexSchema, SearchError};
use std::ops::Bound;
use std::time::Duration;

/// 单页条数的硬上限；插件配置的 `max_limit` 只能收紧它。
pub const MAX_LIMIT: u32 = 1_000;
pub const DEFAULT_LIMIT: u32 = 20;
/// 深分页窗口上限，与 Elasticsearch 默认 `max_result_window` 一致，各引擎行为相同。
pub const MAX_WINDOW: u32 = 10_000;
pub const MAX_TEXT_BYTES: usize = 1_024;
pub const MAX_IN_VALUES: usize = 1_000;

#[derive(Clone, Debug, PartialEq)]
pub enum FilterValue {
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
}

impl From<bool> for FilterValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<i64> for FilterValue {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<i32> for FilterValue {
    fn from(value: i32) -> Self {
        Self::Int(i64::from(value))
    }
}

impl From<f64> for FilterValue {
    fn from(value: f64) -> Self {
        Self::Float(value)
    }
}

impl From<&str> for FilterValue {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

impl From<String> for FilterValue {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

/// 同一请求里的多个 `Filter` 按 AND 组合。
#[derive(Clone, Debug, PartialEq)]
pub enum Filter {
    Eq(String, FilterValue),
    In(String, Vec<FilterValue>),
    Range {
        field: String,
        lower: Bound<FilterValue>,
        upper: Bound<FilterValue>,
    },
}

impl Filter {
    pub fn eq(field: impl Into<String>, value: impl Into<FilterValue>) -> Self {
        Self::Eq(field.into(), value.into())
    }

    pub fn any_of<V, I>(field: impl Into<String>, values: I) -> Self
    where
        V: Into<FilterValue>,
        I: IntoIterator<Item = V>,
    {
        Self::In(field.into(), values.into_iter().map(Into::into).collect())
    }

    pub fn range(
        field: impl Into<String>,
        lower: Bound<FilterValue>,
        upper: Bound<FilterValue>,
    ) -> Self {
        Self::Range {
            field: field.into(),
            lower,
            upper,
        }
    }

    pub fn field(&self) -> &str {
        match self {
            Self::Eq(field, _) | Self::In(field, _) | Self::Range { field, .. } => field,
        }
    }
}

/// 租户与可见性边界。没有默认值：调用方要么给出过滤条件，要么显式声明 `global()`。
#[derive(Clone, Debug, PartialEq)]
pub struct Scope {
    filters: Vec<Filter>,
    global: bool,
}

impl Scope {
    pub fn tenant(field: impl Into<String>, value: impl Into<FilterValue>) -> Self {
        Self::filters(vec![Filter::eq(field, value)])
    }

    pub fn filters(filters: Vec<Filter>) -> Self {
        Self {
            filters,
            global: false,
        }
    }

    /// 只用于本身不分租户的索引，例如公开目录。
    pub fn global() -> Self {
        Self {
            filters: Vec::new(),
            global: true,
        }
    }

    pub fn is_global(&self) -> bool {
        self.global
    }

    pub fn as_filters(&self) -> &[Filter] {
        &self.filters
    }
}

/// 检索排序方向，统一复用 [`kxed_core::SortDirection`]。
pub use kxed_core::SortDirection as SortOrder;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sort {
    pub field: String,
    pub order: SortOrder,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SearchRequest {
    text: String,
    filters: Vec<Filter>,
    sort: Vec<Sort>,
    offset: u32,
    limit: Option<u32>,
    scope: Scope,
}

impl SearchRequest {
    pub fn new(scope: Scope) -> Self {
        Self {
            text: String::new(),
            filters: Vec::new(),
            sort: Vec::new(),
            offset: 0,
            limit: None,
            scope,
        }
    }

    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self
    }

    pub fn filter(mut self, filter: Filter) -> Self {
        self.filters.push(filter);
        self
    }

    pub fn sort(mut self, field: impl Into<String>, order: SortOrder) -> Self {
        self.sort.push(Sort {
            field: field.into(),
            order,
        });
        self
    }

    pub fn page(mut self, offset: u32, limit: u32) -> Self {
        self.offset = offset;
        self.limit = Some(limit);
        self
    }

    pub fn query_text(&self) -> &str {
        self.text.trim()
    }

    pub fn filters(&self) -> &[Filter] {
        &self.filters
    }

    pub fn sorts(&self) -> &[Sort] {
        &self.sort
    }

    pub fn offset(&self) -> u32 {
        self.offset
    }

    pub fn limit(&self) -> u32 {
        self.limit.unwrap_or(DEFAULT_LIMIT)
    }

    pub fn scope(&self) -> &Scope {
        &self.scope
    }

    /// scope 过滤与业务过滤合在一起，引擎统一按 AND 执行。
    pub fn all_filters(&self) -> impl Iterator<Item = &Filter> {
        self.scope.filters.iter().chain(self.filters.iter())
    }

    pub(crate) fn with_default_limit(mut self, limit: u32) -> Self {
        self.limit.get_or_insert(limit);
        self
    }

    /// 每个引擎执行前调用；字段白名单阻止把任意列名拼进查询。
    pub fn validate(&self, schema: &IndexSchema, max_limit: u32) -> Result<(), SearchError> {
        let max_limit = max_limit.min(MAX_LIMIT);
        let limit = self.limit();
        if limit == 0 || limit > max_limit {
            return Err(SearchError::invalid(format!(
                "limit must be between 1 and {max_limit}"
            )));
        }
        if u64::from(self.offset) + u64::from(limit) > u64::from(MAX_WINDOW) {
            return Err(SearchError::invalid(format!(
                "offset + limit must not exceed {MAX_WINDOW}"
            )));
        }
        if self.text.len() > MAX_TEXT_BYTES {
            return Err(SearchError::invalid(format!(
                "text must not exceed {MAX_TEXT_BYTES} bytes"
            )));
        }
        check_filters(schema, &self.scope, &self.filters)?;
        for sort in &self.sort {
            if !schema.is_sortable(&sort.field) {
                return Err(SearchError::invalid(format!(
                    "field {} is not sortable",
                    sort.field
                )));
            }
        }
        Ok(())
    }
}

/// scope 必须显式给出；scope 与业务过滤只能引用 schema 声明的可过滤字段。
pub(crate) fn check_filters(
    schema: &IndexSchema,
    scope: &Scope,
    filters: &[Filter],
) -> Result<(), SearchError> {
    if !scope.global && scope.filters.is_empty() {
        return Err(SearchError::invalid(
            "scope must carry at least one filter; use Scope::global() for an unscoped source",
        ));
    }
    for filter in scope.filters.iter().chain(filters) {
        if !schema.is_filterable(filter.field()) {
            return Err(SearchError::invalid(format!(
                "field {} is not filterable",
                filter.field()
            )));
        }
        if let Filter::In(_, values) = filter {
            if values.is_empty() || values.len() > MAX_IN_VALUES {
                return Err(SearchError::invalid(format!(
                    "an In filter takes 1 to {MAX_IN_VALUES} values"
                )));
            }
        }
    }
    Ok(())
}

/// `AtLeast` 用于只计数到某个上限的引擎，`Unknown` 用于不返回总数的引擎。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Total {
    Exact(u64),
    AtLeast(u64),
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchHits {
    /// 引擎给出的顺序即结果顺序，回表后按它重排。
    pub keys: Vec<String>,
    pub total: Total,
    pub took: Duration,
}
