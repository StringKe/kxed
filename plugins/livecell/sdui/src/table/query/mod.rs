//! 表格查询状态：搜索词、单列搜索、排序、分组、筛选、列可见性与分页。改变结果集的变换一律
//! 复位页码，否则筛掉大半记录之后仍停在第 7 页，用户看到的是一张空表。

mod sort;

pub use sort::{SortDirection, TableGroup, TableSort};

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// 默认每页记录数。
pub const DEFAULT_PER_PAGE: u32 = 25;

/// 每页记录数上限。行选择用当前页数组形状，一次能选中的规模因此有确定上界。
pub const MAX_PER_PAGE: u32 = 100;

/// 一张表当前要取哪批记录。页码是 1-based，`offset` 是 0-based，两者只在这里换算。
/// 列可见性也搭这趟车进 URL，但它不改变结果集，`same_data` 因此把它排除在取数判定之外。
#[derive(Clone, Debug, PartialEq)]
pub struct TableQuery {
    search: String,
    column_searches: BTreeMap<String, String>,
    sort: Option<TableSort>,
    group: Option<TableGroup>,
    filters: BTreeMap<String, Value>,
    visible_columns: Option<BTreeSet<String>>,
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
            column_searches: BTreeMap::new(),
            sort: None,
            group: None,
            filters: BTreeMap::new(),
            visible_columns: None,
            page: 1,
            per_page: DEFAULT_PER_PAGE,
        }
    }

    pub fn search(&self) -> &str {
        &self.search
    }

    /// 逐列搜索词。全局搜索命中哪些列由 `RecordSource` 决定，这里是「只在这一列里搜」。
    pub const fn column_searches(&self) -> &BTreeMap<String, String> {
        &self.column_searches
    }

    pub fn column_search(&self, column: &str) -> Option<&str> {
        self.column_searches.get(column).map(String::as_str)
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

    pub fn group(&self) -> Option<&TableGroup> {
        self.group.as_ref()
    }

    pub const fn filters(&self) -> &BTreeMap<String, Value> {
        &self.filters
    }

    pub fn filter(&self, name: &str) -> Option<&Value> {
        self.filters.get(name)
    }

    /// 当前显式勾选的可切换列。None 表示用户没碰过开关，此时按各列自己的默认可见性渲染。
    pub fn visible_columns(&self) -> Option<&BTreeSet<String>> {
        self.visible_columns.as_ref()
    }

    /// 一列是否可见。只对声明了 `toggleable` 的列有意义，`hidden_by_default` 是列自己的默认态。
    pub fn column_visible(&self, column: &str, hidden_by_default: bool) -> bool {
        match &self.visible_columns {
            Some(columns) => columns.contains(column),
            None => !hidden_by_default,
        }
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

    /// 两个查询是否会取回同一批记录。列可见性只影响渲染，不参与判定，
    /// 切换一列显示与否因此不会触发重新取数，也不会连带清空选中。
    pub fn same_data(&self, other: &Self) -> bool {
        self.search == other.search
            && self.column_searches == other.column_searches
            && self.sort == other.sort
            && self.group == other.group
            && self.filters == other.filters
            && self.page == other.page
            && self.per_page == other.per_page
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

    pub fn set_group(&mut self, group: Option<TableGroup>) {
        self.group = group;
        self.page = 1;
    }

    pub fn set_search(&mut self, search: impl Into<String>) {
        self.search = search.into();
        self.page = 1;
    }

    /// 空串即清除这一列的搜索词。
    pub fn set_column_search(&mut self, column: impl Into<String>, search: impl Into<String>) {
        let column = column.into();
        let search = search.into();
        if search.is_empty() {
            self.column_searches.remove(&column);
        } else {
            self.column_searches.insert(column, search);
        }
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

    /// 列可见性不改变结果集，写入它不复位页码。
    pub fn set_visible_columns(&mut self, columns: Option<BTreeSet<String>>) {
        self.visible_columns = columns;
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

    pub fn with_column_search(
        mut self,
        column: impl Into<String>,
        search: impl Into<String>,
    ) -> Self {
        self.set_column_search(column, search);
        self
    }

    pub fn with_sort(mut self, sort: TableSort) -> Self {
        self.set_sort(Some(sort));
        self
    }

    pub fn with_group(mut self, group: TableGroup) -> Self {
        self.set_group(Some(group));
        self
    }

    pub fn with_filter(mut self, name: impl Into<String>, value: Value) -> Self {
        self.set_filter(name, value);
        self
    }

    pub fn with_visible_columns(
        mut self,
        columns: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        self.set_visible_columns(Some(columns.into_iter().map(Into::into).collect()));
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
