//! 由当前查询派生的地址。排序、分页、清除筛选与分组都是可分享、可回退的链接。

use super::TableState;
use crate::sdui::table::query::{SortDirection, TableGroup, TablePagination, TableQuery};
use crate::sdui::table::tab::FilterTabs;

impl TableState {
    /// 把一个查询写成本页地址。其他表与未知键原样保留，浏览器 Navigate 回来后 `read_query_string` 能重建出同一个查询。
    pub fn url_for(&self, query: &TableQuery) -> String {
        let encoded = self.url.encode(&self.location_query, query, &self.defaults);
        if encoded.is_empty() {
            self.path.clone()
        } else {
            format!("{}?{}", self.path, encoded)
        }
    }

    /// 当前查询与地址栏是否一致。列显隐、列顺序与密度这类事件返回 `Unchanged`，但同样要写回 URL；产品据此在 `Unchanged` 时决定要不要调用 `sync_url`。
    pub fn matches_location(&self) -> bool {
        self.url.decode(&self.location_query, &self.defaults) == self.query
    }

    pub fn page_url(&self, page: u32) -> String {
        let mut query = self.query.clone();
        query.set_page(page);
        self.url_for(&query)
    }

    /// 列头链接：点一次走一格升序 -> 降序 -> 清除。
    pub fn sort_url(&self, column: &str) -> String {
        let mut query = self.query.clone();
        query.toggle_sort(column);
        self.url_for(&query)
    }

    /// Shift+点击列头链接：保留其余排序键，对本列执行 升序 -> 降序 -> 移除。
    pub fn multi_sort_url(&self, column: &str) -> String {
        let mut query = self.query.clone();
        query.toggle_multi_sort(column);
        self.url_for(&query)
    }

    /// 清掉这几维筛选之后的地址。指示条上的每一颗都是一个可分享、可回退的链接，浏览器回退因此能把刚清掉的筛选原样带回来。
    pub fn clear_filters_url<S: AsRef<str>>(&self, names: &[S]) -> String {
        let mut query = self.query.clone();
        for name in names {
            query.clear_filter(name.as_ref());
        }
        self.url_for(&query)
    }

    /// 清掉全部筛选、全局搜索与单列搜索之后的地址。
    pub fn clear_all_filters_url(&self) -> String {
        let mut query = self.query.clone();
        query.clear_filters();
        query.set_search("");
        for column in self
            .query
            .column_searches()
            .keys()
            .cloned()
            .collect::<Vec<_>>()
        {
            query.set_column_search(column, "");
        }
        self.url_for(&query)
    }

    /// 切换分组列的链接。传入当前分组列等于取消分组。
    pub fn group_url(&self, column: &str) -> String {
        let mut query = self.query.clone();
        let same = query.group().is_some_and(|group| group.column() == column);
        let next = (!same && !column.is_empty())
            .then(|| TableGroup::new(column, SortDirection::Ascending));
        query.set_group(next);
        self.url_for(&query)
    }

    /// 切换顶部筛选标签的链接：保留当前筛选器与搜索词，并重置分页。
    pub fn tab_url(&self, tab: &str) -> String {
        let mut query = self.query.clone();
        query.set_tab((!tab.is_empty()).then(|| tab.to_string()));
        self.url_for(&query)
    }

    /// 同时写入多维筛选值之后的地址，日期区间预设用它一步写入起止两端并重置分页。
    pub fn set_filters_url(&self, pairs: &[(&str, &str)]) -> String {
        let mut query = self.query.clone();
        for (name, value) in pairs {
            query.set_filter(*name, serde_json::Value::String((*value).to_string()));
        }
        self.url_for(&query)
    }

    /// 登记顶部标签组的能力与附加筛选条件；激活标签时自动把附加筛选并入发给数据源的查询。
    pub fn declare_tabs(&mut self, tabs: &FilterTabs) {
        if tabs.is_empty() {
            return;
        }
        let merged = self
            .url
            .capabilities()
            .clone()
            .tabs(tabs.items().iter().map(|tab| tab.key().to_string()))
            .filters(tabs.filter_keys());
        self.url = self.url.clone().with_capabilities(merged);
        self.tab_filters = tabs.tab_filters_map();
        self.default_tab = tabs.default_key().map(str::to_string);
    }

    pub(super) fn source_query(&self) -> TableQuery {
        let mut capabilities = self.capabilities().including(&self.defaults);
        let mut query = self.query.clone();
        let active_tab = query
            .tab()
            .or(self.defaults.tab())
            .or(self.default_tab.as_deref())
            .map(str::to_string);
        if let Some(extra) = active_tab
            .as_deref()
            .and_then(|key| self.tab_filters.get(key))
        {
            let page = query.pagination().clone();
            capabilities = capabilities.filters(extra.keys().cloned());
            for (name, value) in extra {
                query.set_filter(name.clone(), value.clone());
            }
            self.restore_pagination(&mut query, page);
        }
        query.with_capabilities(capabilities)
    }

    pub(super) fn restore_pagination(&self, query: &mut TableQuery, page: TablePagination) {
        match page {
            TablePagination::Page(n) => query.set_page(n),
            TablePagination::Cursor(token) => query.set_cursor(token),
        }
    }
}
