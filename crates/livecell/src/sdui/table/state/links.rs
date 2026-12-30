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

    /// 把 `base` 接上表格当前的查询串：与 [`Self::url_for`] 同一套键，不带页码、游标与每页条数。下载与报表地址用它拿到列表此刻的范围。`base` 里已有的键以 `base` 为准。与默认值相同的条件不写出，读这个地址的一方要带同一份默认值解析。
    pub fn url_with_query(&self, base: &str) -> String {
        let mut query = self.query.clone();
        query.set_per_page(self.defaults.per_page());
        let fixed = base.split_once('?').map_or("", |(_, fixed)| fixed);
        // 解析端同名键取最后一个值，接在后面的重复键会盖掉固定参数。
        let repeats_fixed = |pair: &str| {
            form_urlencoded::parse(pair.as_bytes()).any(|(key, _)| {
                form_urlencoded::parse(fixed.as_bytes()).any(|(taken, _)| taken == key)
            })
        };
        let encoded = self
            .url
            .encode(&self.location_query, &query, &self.defaults)
            .split('&')
            .filter(|pair| !repeats_fixed(pair))
            .collect::<Vec<_>>()
            .join("&");
        match (encoded.is_empty(), base.contains('?')) {
            (true, _) => base.to_owned(),
            (false, true) => format!("{base}&{encoded}"),
            (false, false) => format!("{base}?{encoded}"),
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

    /// 列头链接：按默认排序规则走下一跳排序。
    pub fn sort_url(&self, column: &str) -> String {
        let mut query = self.query.clone();
        query.toggle_sort_with_defaults(column, &self.defaults);
        self.url_for(&query)
    }

    /// Shift+点击列头链接：保留其余排序键，对本列执行感知默认排序的组合切换。
    pub fn multi_sort_url(&self, column: &str) -> String {
        let mut query = self.query.clone();
        query.toggle_multi_sort_with_defaults(column, &self.defaults);
        self.url_for(&query)
    }

    /// 预计算表头排序链接模板：一次编码非排序查询维度，渲染多列时避免每列重复克隆 `TableQuery` 与解析 URL。
    pub(crate) fn sort_url_template(&self) -> crate::sdui::table::url::SortUrlTemplate {
        self.url.sort_url_template(
            &self.path,
            &self.location_query,
            &self.query,
            &self.defaults,
        )
    }

    /// 这几维筛选回到默认值（没有默认值就清掉）之后的地址。指示条上的每一颗都是一个可分享、可回退的链接，浏览器回退因此能把刚清掉的筛选原样带回来。
    pub fn clear_filters_url<S: AsRef<str>>(&self, names: &[S]) -> String {
        let mut query = self.query.clone();
        for name in names {
            let name = name.as_ref();
            match self.defaults.filter(name) {
                Some(value) => query.set_filter(name, value.clone()),
                None => query.clear_filter(name),
            }
        }
        self.url_for(&query)
    }

    /// 结果集是否被用户加的条件收窄。与 `defaults` 相同的取值是页面声明的初始范围，不算；清掉默认值只会放宽范围，也不算。
    pub fn has_active_filters(&self) -> bool {
        let (query, defaults) = (&self.query, &self.defaults);
        self.has_active_search()
            || query.column_searches().iter().any(|(column, term)| {
                !term.trim().is_empty() && defaults.column_searches().get(column) != Some(term)
            })
            || query
                .filters()
                .iter()
                .any(|(name, value)| defaults.filter(name) != Some(value))
    }

    pub(crate) fn has_active_search(&self) -> bool {
        let term = self.query.search();
        !term.trim().is_empty() && term != self.defaults.search()
    }

    /// 全部筛选、全局搜索与单列搜索回到默认值之后的地址。
    pub fn clear_all_filters_url(&self) -> String {
        let mut query = self.query.clone();
        query.reset_filters_to(&self.defaults);
        self.url_for(&query)
    }

    /// 清掉全局搜索词之后的地址，保留其他已生效筛选条件。
    pub fn clear_search_url(&self) -> String {
        let mut query = self.query.clone();
        query.set_search("");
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

    /// 切换顶部筛选标签的链接：重置分页；标签组声明了 `reset_filters_on_switch` 时同时清空筛选与搜索词，否则保留。
    pub fn tab_url(&self, tab: &str) -> String {
        let mut query = self.query.clone();
        self.switch_tab(&mut query, (!tab.is_empty()).then(|| tab.to_string()));
        self.url_for(&query)
    }

    /// 点当前激活的标签不算切换，不清空筛选。清空回到 `defaults`，`table_defaults()` 的固定范围不能因切标签丢掉。
    pub(super) fn switch_tab(&self, query: &mut TableQuery, tab: Option<String>) {
        if self.tabs_reset_filters
            && self.active_tab(tab.as_deref()) != self.active_tab(query.tab())
        {
            query.reset_filters_to(&self.defaults);
        }
        query.set_tab(tab);
    }

    /// 与 `FilterTabs::active` 同一套回落规则：已不在当前标签组里的键按默认标签处理，取数与高亮才不会错位。
    fn active_tab<'a>(&'a self, tab: Option<&'a str>) -> Option<&'a str> {
        let declared =
            |key: &&str| self.tab_filters.is_empty() || self.tab_filters.contains_key(*key);
        tab.filter(declared)
            .or(self.defaults.tab().filter(declared))
            .or(self.default_tab.as_deref())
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
    /// 标签组可按 viewer 动态生成，每次登记都整体替换上一次的标签键、附加筛选与切换策略。
    pub fn declare_tabs(&mut self, tabs: &FilterTabs) {
        self.tab_filters = tabs.tab_filters_map();
        self.default_tab = tabs.default_key().map(str::to_string);
        self.tabs_reset_filters = tabs.should_reset_filters_on_switch();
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
    }

    /// 交给数据源的查询：当前查询并入激活标签的附加筛选。导出与页头统计用它，范围才与表格一致。
    pub fn source_query(&self) -> TableQuery {
        let mut capabilities = self.capabilities().including(&self.defaults);
        let mut query = self.query.clone();
        if let Some(extra) = self
            .active_tab(query.tab())
            .and_then(|key| self.tab_filters.get(key))
            .filter(|extra| !extra.is_empty())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_parameters_of_the_base_beat_same_named_location_keys() {
        let mut state = TableState::new("orders", crate::sdui::table::MemoryRecords::new([]));
        state.read_location("/orders", Some("export_tz=UTC&keep=1"));
        assert_eq!(
            state.url_with_query("/export?export_tz=Asia/Dubai"),
            "/export?export_tz=Asia/Dubai&keep=1"
        );
    }

    #[test]
    fn table_source_filters_follow_the_highlight_after_tab_set_changes() {
        use crate::sdui::table::{MemoryRecords, TableTab};
        use serde_json::json;

        for fallback in ["ready", "pending"] {
            let tabs = FilterTabs::make([
                TableTab::make("ready", "Ready").filter("status", json!("ready")),
                TableTab::make("pending", "Pending").filter("status", json!("pending")),
                TableTab::make("all", "All"),
            ])
            .default_tab(fallback);
            for requested in [
                None,
                Some("ready"),
                Some("pending"),
                Some("all"),
                Some("gone"),
                Some("old"),
            ] {
                let mut state = TableState::new("orders", MemoryRecords::new([]));
                state.declare_tabs(&tabs);
                state.query.set_tab(requested.map(str::to_owned));
                let active = tabs.active(requested).expect("visible tab").key();
                let query = state.source_query();
                let want = (active != "all").then_some(active);
                let got = query.filter("status").and_then(serde_json::Value::as_str);
                assert_eq!(got, want, "{fallback}, {requested:?}");
            }
        }
    }
}
