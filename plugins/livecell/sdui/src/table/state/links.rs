//! 由当前查询派生的地址。排序、分页、清除筛选与分组都是可分享、可回退的链接。

use super::TableState;
use crate::table::query::{SortDirection, TableGroup, TableQuery};

impl TableState {
    /// 把一个查询写成本页地址。其他表与未知键原样保留，浏览器 Navigate 回来后
    /// `read_query_string` 能重建出同一个查询。
    pub fn url_for(&self, query: &TableQuery) -> String {
        let encoded = self.url.encode(&self.location_query, query, &self.defaults);
        if encoded.is_empty() {
            self.path.clone()
        } else {
            format!("{}?{}", self.path, encoded)
        }
    }

    /// 当前查询与地址栏是否一致。列显隐、列顺序与密度这类事件返回 `Unchanged`，
    /// 但同样要写回 URL；产品据此在 `Unchanged` 时决定要不要调用 `sync_url`。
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

    /// 清掉这几维筛选之后的地址。指示条上的每一颗都是一个可分享、可回退的链接，
    /// 浏览器回退因此能把刚清掉的筛选原样带回来。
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
}
