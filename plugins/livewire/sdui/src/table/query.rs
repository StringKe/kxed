//! 表格查询状态：搜索词、排序、筛选与分页。改变结果集的变换一律复位页码，
//! 否则筛掉大半记录之后仍停在第 7 页，用户看到的是一张空表。

use serde_json::Value;
use std::collections::BTreeMap;

/// 默认每页记录数。
pub const DEFAULT_PER_PAGE: u32 = 25;

/// 每页记录数上限。行选择用当前页数组形状，一次能选中的规模因此有确定上界。
pub const MAX_PER_PAGE: u32 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SortDirection {
    Ascending,
    Descending,
}

impl SortDirection {
    /// URL 与 wire 上的写法。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ascending => "asc",
            Self::Descending => "desc",
        }
    }

    /// `aria-sort` 的取值，列头直接用它标注当前排序。
    pub const fn aria_sort(self) -> &'static str {
        match self {
            Self::Ascending => "ascending",
            Self::Descending => "descending",
        }
    }

    pub const fn reversed(self) -> Self {
        match self {
            Self::Ascending => Self::Descending,
            Self::Descending => Self::Ascending,
        }
    }

    /// 无法识别的方向返回 None，调用方保留原状态而不是猜一个。
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "asc" | "ascending" => Some(Self::Ascending),
            "desc" | "descending" => Some(Self::Descending),
            _ => None,
        }
    }
}

/// 当前排序：一列加一个方向。「没有排序」由 `Option<TableSort>` 的 None 表达。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableSort {
    column: String,
    direction: SortDirection,
}

impl TableSort {
    pub fn new(column: impl Into<String>, direction: SortDirection) -> Self {
        Self {
            column: column.into(),
            direction,
        }
    }

    pub fn ascending(column: impl Into<String>) -> Self {
        Self::new(column, SortDirection::Ascending)
    }

    pub fn descending(column: impl Into<String>) -> Self {
        Self::new(column, SortDirection::Descending)
    }

    pub fn column(&self) -> &str {
        &self.column
    }

    pub const fn direction(&self) -> SortDirection {
        self.direction
    }
}

/// 一张表当前要取哪批记录。页码是 1-based，`offset` 是 0-based，两者只在这里换算。
#[derive(Clone, Debug, PartialEq)]
pub struct TableQuery {
    search: String,
    sort: Option<TableSort>,
    filters: BTreeMap<String, Value>,
    page: u32,
    per_page: u32,
}

impl Default for TableQuery {
    fn default() -> Self {
        Self::new()
    }
}

impl TableQuery {
    pub const fn new() -> Self {
        Self {
            search: String::new(),
            sort: None,
            filters: BTreeMap::new(),
            page: 1,
            per_page: DEFAULT_PER_PAGE,
        }
    }

    pub fn search(&self) -> &str {
        &self.search
    }

    pub fn sort(&self) -> Option<&TableSort> {
        self.sort.as_ref()
    }

    /// 某一列当前的排序方向，列头据此渲染 `aria-sort` 与方向图标。
    pub fn sort_direction(&self, column: &str) -> Option<SortDirection> {
        self.sort
            .as_ref()
            .filter(|sort| sort.column() == column)
            .map(TableSort::direction)
    }

    pub const fn filters(&self) -> &BTreeMap<String, Value> {
        &self.filters
    }

    pub fn filter(&self, name: &str) -> Option<&Value> {
        self.filters.get(name)
    }

    pub const fn page(&self) -> u32 {
        self.page
    }

    pub const fn per_page(&self) -> u32 {
        self.per_page
    }

    /// 数据源要跳过的记录数。页码从 1 数，偏移量从 0 数，第 1 页的偏移量是 0。
    pub const fn offset(&self) -> u64 {
        (self.page.saturating_sub(1) as u64).saturating_mul(self.per_page as u64)
    }

    /// 点一次列头之后的排序：升序 -> 降序 -> 清除，三态循环。
    pub fn next_sort(&self, column: &str) -> Option<TableSort> {
        match &self.sort {
            Some(current) if current.column() == column => match current.direction() {
                SortDirection::Ascending => Some(TableSort::descending(column)),
                SortDirection::Descending => None,
            },
            _ => Some(TableSort::ascending(column)),
        }
    }

    pub fn set_sort(&mut self, sort: Option<TableSort>) {
        self.sort = sort;
        self.page = 1;
    }

    pub fn toggle_sort(&mut self, column: &str) {
        let next = self.next_sort(column);
        self.set_sort(next);
    }

    pub fn set_search(&mut self, search: impl Into<String>) {
        self.search = search.into();
        self.page = 1;
    }

    /// 空值即清除：Null、空串与空数组都表示这一维不再筛选。
    pub fn set_filter(&mut self, name: impl Into<String>, value: Value) {
        let name = name.into();
        if is_blank(&value) {
            self.filters.remove(&name);
        } else {
            self.filters.insert(name, value);
        }
        self.page = 1;
    }

    pub fn clear_filter(&mut self, name: &str) {
        self.filters.remove(name);
        self.page = 1;
    }

    pub fn clear_filters(&mut self) {
        self.filters.clear();
        self.page = 1;
    }

    /// 页码低于 1 一律按第 1 页处理，避免 offset 下溢。
    pub fn set_page(&mut self, page: u32) {
        self.page = page.max(1);
    }

    /// 每页记录数被夹在 1..=MAX_PER_PAGE，客户端传什么都不会超发。
    pub fn set_per_page(&mut self, per_page: u32) {
        self.per_page = per_page.clamp(1, MAX_PER_PAGE);
        self.page = 1;
    }

    pub fn with_search(mut self, search: impl Into<String>) -> Self {
        self.set_search(search);
        self
    }

    pub fn with_sort(mut self, sort: TableSort) -> Self {
        self.set_sort(Some(sort));
        self
    }

    pub fn with_filter(mut self, name: impl Into<String>, value: Value) -> Self {
        self.set_filter(name, value);
        self
    }

    pub fn with_page(mut self, page: u32) -> Self {
        self.set_page(page);
        self
    }

    pub fn with_per_page(mut self, per_page: u32) -> Self {
        self.set_per_page(per_page);
        self
    }
}

fn is_blank(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(items) => items.is_empty(),
        _ => false,
    }
}
