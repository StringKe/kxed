//! 浏览器可以驱动的查询维度白名单。URL 与 wire 只落在声明过的键上，否则未展示的字段可以被拿来逐字符筛选、搜索或排序，从结果集变化反推出隐藏列的值。

use super::{FilterMatch, FilterOp, TableQuery, MAX_FILTER_RULES};
use std::collections::{BTreeMap, BTreeSet};

/// 一张表向浏览器开放的查询能力，默认全部关闭。`Table::capabilities` 按列与筛选器的声明生成它；工具条里不经 `TableFilter` 注册的自定义筛选控件需要在这里另外补上键。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableCapabilities {
    global_search: bool,
    sortable: BTreeSet<String>,
    searchable: BTreeSet<String>,
    filters: BTreeSet<String>,
    groups: BTreeSet<String>,
    tabs: BTreeSet<String>,
    columns: Vec<String>,
    advanced_filters: BTreeMap<String, BTreeSet<FilterOp>>,
    composite_groups: BTreeMap<String, Vec<Vec<String>>>,
    allow_filter_or: bool,
    max_filter_conditions: usize,
}

impl Default for TableCapabilities {
    fn default() -> Self {
        Self {
            global_search: false,
            sortable: BTreeSet::new(),
            searchable: BTreeSet::new(),
            filters: BTreeSet::new(),
            groups: BTreeSet::new(),
            tabs: BTreeSet::new(),
            columns: Vec::new(),
            advanced_filters: BTreeMap::new(),
            composite_groups: BTreeMap::new(),
            allow_filter_or: false,
            max_filter_conditions: MAX_FILTER_RULES,
        }
    }
}

impl TableCapabilities {
    pub fn new() -> Self {
        Self::default()
    }

    /// 开放工具条上的全局搜索。
    pub fn global_search(mut self) -> Self {
        self.global_search = true;
        self
    }

    /// 可作为排序列的键，对应列的 `sort_key`。
    pub fn sortable(mut self, keys: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.sortable.extend(keys.into_iter().map(Into::into));
        self
    }

    /// 可单列搜索的键，对应列的 `search_key`。
    pub fn searchable(mut self, keys: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.searchable.extend(keys.into_iter().map(Into::into));
        self
    }

    /// 可作为 `f_<名>` 的筛选键。
    pub fn filters(mut self, keys: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.filters.extend(keys.into_iter().map(Into::into));
        self
    }

    /// 可作为分组列的键。
    pub fn groups(mut self, keys: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.groups.extend(keys.into_iter().map(Into::into));
        self
    }

    /// 可作为顶部筛选标签的键。
    pub fn tabs(mut self, keys: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.tabs.extend(keys.into_iter().map(Into::into));
        self
    }

    /// 开放某字段的高级筛选操作符集合。
    pub fn advanced_filter(
        mut self,
        field: impl Into<String>,
        ops: impl IntoIterator<Item = FilterOp>,
    ) -> Self {
        self.advanced_filters
            .entry(field.into())
            .or_default()
            .extend(ops);
        self
    }

    /// 是否允许高级筛选使用 OR（`FilterMatch::Any`）组合。
    pub fn with_allow_filter_or(mut self, allow: bool) -> Self {
        self.allow_filter_or = allow;
        self
    }

    /// 限制 URL 与 wire 上允许接收的高级筛选条件条数上限。
    pub fn with_max_filter_conditions(mut self, max: usize) -> Self {
        self.max_filter_conditions = max;
        self
    }

    /// 表格声明的列名，按声明顺序。列设置的顺序与 URL 上的 `<表>_order` 只能排列这些列，未声明的名字被丢弃。
    pub fn columns(mut self, names: impl IntoIterator<Item = impl Into<String>>) -> Self {
        for name in names.into_iter().map(Into::into) {
            if !self.columns.contains(&name) {
                self.columns.push(name);
            }
        }
        self
    }

    /// 注册复合前置条件组的各维度筛选键列表，供切维度时清理兄弟草稿而不信任客户端输入。
    pub fn composite_group(mut self, id: impl Into<String>, option_keys: Vec<Vec<String>>) -> Self {
        self.composite_groups.insert(id.into(), option_keys);
        self
    }

    pub fn composite_option_keys(&self, id: &str) -> Option<&[Vec<String>]> {
        self.composite_groups.get(id).map(Vec::as_slice)
    }

    /// 合并另一份声明，自定义筛选控件的键可以这样并入 `Table::capabilities` 的结果。
    pub fn merge(mut self, other: Self) -> Self {
        self.global_search |= other.global_search;
        self.sortable.extend(other.sortable);
        self.searchable.extend(other.searchable);
        self.filters.extend(other.filters);
        self.groups.extend(other.groups);
        self.tabs.extend(other.tabs);
        for (field, ops) in other.advanced_filters {
            self.advanced_filters.entry(field).or_default().extend(ops);
        }
        self.composite_groups.extend(other.composite_groups);
        self.allow_filter_or |= other.allow_filter_or;
        self.max_filter_conditions = self.max_filter_conditions.min(other.max_filter_conditions);
        self.columns(other.columns)
    }

    pub fn declared_columns(&self) -> &[String] {
        &self.columns
    }

    /// 把一份列顺序收敛到声明过的列：先按给定顺序保留声明过的列，再把没提到的列按声明顺序补齐。
    /// 没有声明任何列时原样保留，服务端直接构造的查询不受影响。
    pub fn order_columns(&self, order: &[String]) -> Vec<String> {
        if self.columns.is_empty() {
            return order.to_vec();
        }
        let mut result: Vec<String> = order
            .iter()
            .filter(|name| self.columns.contains(name))
            .cloned()
            .collect();
        for name in &self.columns {
            if !result.contains(name) {
                result.push(name.clone());
            }
        }
        result
    }

    pub const fn allows_global_search(&self) -> bool {
        self.global_search
    }

    pub fn allows_sort(&self, column: &str) -> bool {
        self.sortable.contains(column)
    }

    pub fn allows_column_search(&self, column: &str) -> bool {
        self.searchable.contains(column)
    }

    pub fn allows_filter(&self, name: &str) -> bool {
        self.filters.contains(name)
    }

    pub fn allows_group(&self, column: &str) -> bool {
        self.groups.contains(column)
    }

    pub fn allows_tab(&self, key: &str) -> bool {
        self.tabs.contains(key)
    }

    pub fn has_tabs(&self) -> bool {
        !self.tabs.is_empty()
    }

    pub fn allows_advanced_filter(&self, field: &str, op: FilterOp) -> bool {
        self.advanced_filters
            .get(field)
            .is_some_and(|ops| ops.contains(&op))
    }

    pub fn allowed_filter_ops(&self, field: &str) -> Option<&BTreeSet<FilterOp>> {
        self.advanced_filters.get(field)
    }

    pub fn advanced_filter_fields(&self) -> &BTreeMap<String, BTreeSet<FilterOp>> {
        &self.advanced_filters
    }

    pub const fn allows_filter_or(&self) -> bool {
        self.allow_filter_or
    }

    pub const fn max_filter_conditions(&self) -> usize {
        self.max_filter_conditions
    }

    /// 声明了可排序的键。
    pub fn sortable_columns(&self) -> impl Iterator<Item = &str> + '_ {
        self.sortable.iter().map(String::as_str)
    }

    /// 声明了单列搜索的键。数据源没有自己的全局搜索路径时，全局搜索只比对这些键。
    pub fn searchable_columns(&self) -> impl Iterator<Item = &str> + '_ {
        self.searchable.iter().map(String::as_str)
    }

    /// 默认排序列已经决定了可见顺序，只翻转它的方向不暴露新信息，round-trip 也因此闭合。
    pub(crate) fn allows_sort_in(&self, column: &str, defaults: &TableQuery) -> bool {
        self.allows_sort(column) || defaults.sorts().iter().any(|sort| sort.column() == column)
    }

    pub(crate) fn allows_group_in(&self, column: &str, defaults: &TableQuery) -> bool {
        self.allows_group(column)
            || defaults
                .group()
                .is_some_and(|group| group.column() == column)
    }

    pub(crate) fn allows_tab_in(&self, key: &str, defaults: &TableQuery) -> bool {
        self.allows_tab(key) || defaults.tab() == Some(key)
    }

    /// 交给数据源的那一份：服务端写进 defaults 的维度同样是声明，数据源照常执行它们。
    pub(crate) fn including(&self, defaults: &TableQuery) -> Self {
        let mut merged = self.clone();
        for sort in defaults.sorts() {
            merged.sortable.insert(sort.column().to_string());
        }
        if let Some(group) = defaults.group() {
            merged.groups.insert(group.column().to_string());
        }
        if let Some(tab) = defaults.tab() {
            merged.tabs.insert(tab.to_string());
        }
        merged.filters.extend(defaults.filters().keys().cloned());
        merged
            .searchable
            .extend(defaults.column_searches().keys().cloned());
        for condition in defaults.conditions() {
            merged
                .advanced_filters
                .entry(condition.field.clone())
                .or_default()
                .insert(condition.op);
        }
        if defaults.filter_match() == FilterMatch::Any {
            merged.allow_filter_or = true;
        }
        merged
    }
}
