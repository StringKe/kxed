//! 改变结果集后重置页码或游标边界，避免沿用变更前的分页位置查询新的结果集。

mod capabilities;
mod pagination;
mod sort;
mod view;

pub use capabilities::TableCapabilities;
pub use pagination::{PaginationMode, TablePagination};
pub use sort::{SortDirection, TableGroup, TableSort};
pub use view::TableDensity;

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// 默认每页记录数。
pub const DEFAULT_PER_PAGE: u32 = 25;

/// 每页记录数上限。行选择用当前页数组形状，一次能选中的规模因此有确定上界。
pub const MAX_PER_PAGE: u32 = 100;

/// 搜索词的字符上限：它按每个可搜索列拼进 LIKE 条件，更长的输入只放大数据库的比对开销。
pub const MAX_SEARCH_CHARS: usize = 256;

/// 分页模式与查询条件一起进入 URL；列可见性不改变结果集，不参与重新取数的判定。
#[derive(Clone, Debug, PartialEq)]
pub struct TableQuery {
    search: String,
    column_searches: BTreeMap<String, String>,
    sort: Option<TableSort>,
    group: Option<TableGroup>,
    filters: BTreeMap<String, Value>,
    tab: Option<String>,
    visible_columns: Option<BTreeSet<String>>,
    column_order: Option<Vec<String>>,
    density: Option<TableDensity>,
    tree_parent: Option<String>,
    pagination: TablePagination,
    pagination_mode: PaginationMode,
    per_page: u32,
    capabilities: Option<Arc<TableCapabilities>>,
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
            tab: None,
            visible_columns: None,
            column_order: None,
            density: None,
            tree_parent: None,
            pagination: TablePagination::Page(1),
            pagination_mode: PaginationMode::Standard,
            per_page: DEFAULT_PER_PAGE,
            capabilities: None,
        }
    }

    pub fn search(&self) -> &str {
        &self.search
    }

    /// 本次查询携带的能力声明。`TableState` 交给数据源的查询总是带着它；None 表示查询完全由服务端代码构造，没有经过 URL 或 wire。
    pub fn capabilities(&self) -> Option<&TableCapabilities> {
        self.capabilities.as_deref()
    }

    pub fn with_capabilities(mut self, capabilities: impl Into<Arc<TableCapabilities>>) -> Self {
        self.capabilities = Some(capabilities.into());
        self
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

    pub fn tab(&self) -> Option<&str> {
        self.tab.as_deref()
    }

    /// 切换顶部标签页，保留现有筛选器并复位分页。
    pub fn set_tab(&mut self, tab: Option<String>) {
        self.tab = tab.filter(|key| !key.is_empty());
        self.reset_pagination();
    }

    pub fn with_tab(mut self, tab: impl Into<String>) -> Self {
        self.set_tab(Some(tab.into()));
        self
    }

    /// 当前显式勾选的可切换列。None 表示用户没碰过开关，此时按各列自己的默认可见性渲染。
    pub fn visible_columns(&self) -> Option<&BTreeSet<String>> {
        self.visible_columns.as_ref()
    }

    /// 一列是否可见。只对声明了 `toggleable` 的列有意义，`hidden_by_default` 是列自己的默认态。
    pub fn is_column_visible(&self, column: &str, hidden_by_default: bool) -> bool {
        match &self.visible_columns {
            Some(columns) => columns.contains(column),
            None => !hidden_by_default,
        }
    }

    pub const fn per_page(&self) -> u32 {
        self.per_page
    }

    /// 两个查询是否会取回同一批记录。列可见性、列顺序与密度只影响渲染，不参与判定，切换一列显示与否因此不会触发重新取数，也不会连带清空选中。
    pub fn has_same_data(&self, other: &Self) -> bool {
        self.search == other.search
            && self.tree_parent == other.tree_parent
            && self.column_searches == other.column_searches
            && self.sort == other.sort
            && self.group == other.group
            && self.filters == other.filters
            && self.tab == other.tab
            && self.pagination == other.pagination
            && self.pagination_mode == other.pagination_mode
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
        self.reset_pagination();
    }

    pub fn toggle_sort(&mut self, column: &str) {
        let next = self.next_sort(column);
        self.set_sort(next);
    }

    pub fn set_group(&mut self, group: Option<TableGroup>) {
        self.group = group;
        self.reset_pagination();
    }

    /// 超过 `MAX_SEARCH_CHARS` 的部分被截掉。
    pub fn set_search(&mut self, search: impl Into<String>) {
        self.search = bounded_search(search.into());
        self.reset_pagination();
    }

    /// 空串即清除这一列的搜索词；超过 `MAX_SEARCH_CHARS` 的部分被截掉。
    pub fn set_column_search(&mut self, column: impl Into<String>, search: impl Into<String>) {
        let column = column.into();
        let search = bounded_search(search.into());
        if search.is_empty() {
            self.column_searches.remove(&column);
        } else {
            self.column_searches.insert(column, search);
        }
        self.reset_pagination();
    }

    /// 空值即清除：Null、空串与空数组都表示移除这一维筛选。
    pub fn set_filter(&mut self, name: impl Into<String>, value: Value) {
        let name = name.into();
        if is_blank(&value) {
            self.filters.remove(&name);
        } else {
            self.filters.insert(name, value);
        }
        self.reset_pagination();
    }

    pub fn clear_filter(&mut self, name: &str) {
        self.filters.remove(name);
        self.reset_pagination();
    }

    pub fn clear_filters(&mut self) {
        self.filters.clear();
        self.reset_pagination();
    }

    /// 列可见性不改变结果集，写入它不复位页码。
    pub fn set_visible_columns(&mut self, columns: Option<BTreeSet<String>>) {
        self.visible_columns = columns;
    }

    /// 每页记录数被夹在 1..=MAX_PER_PAGE，客户端传什么都不会超发。
    pub fn set_per_page(&mut self, per_page: u32) {
        self.per_page = per_page.clamp(1, MAX_PER_PAGE);
        self.reset_pagination();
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

fn bounded_search(mut search: String) -> String {
    if let Some((end, _)) = search.char_indices().nth(MAX_SEARCH_CHARS) {
        search.truncate(end);
    }
    search
}

fn is_blank(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(items) => items.is_empty(),
        _ => false,
    }
}
