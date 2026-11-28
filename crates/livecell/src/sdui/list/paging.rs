//! 列表的翻页地址：页码、上一页与下一页、游标，以及「加载更多」。全部是导航链接，新地址上重新 mount 并取数，浏览器回退与粘贴链接都落回同一份列表。

use super::state::{ListPaging, ListState, KEY_MORE, MAX_MORE_PAGES};
use crate::sdui::layouts::query;
use crate::sdui::table::TableQuery;

impl ListState {
    pub(super) fn query_at(&self, page: u32) -> TableQuery {
        let mut query = self.query.clone();
        if !query.uses_cursor() {
            query.set_page(page);
        }
        query
    }

    pub fn total_pages(&self) -> Option<u32> {
        if self.query.uses_cursor() {
            return None;
        }
        let per_page = u64::from(self.query.per_page().max(1));
        self.total
            .map(|total| total.div_ceil(per_page).clamp(1, u64::from(u32::MAX)) as u32)
    }

    pub fn has_previous_page(&self) -> bool {
        match &self.cursors {
            Some(cursors) => cursors.previous().is_some(),
            None => self.query.page() > 1,
        }
    }

    pub fn has_next_page(&self) -> bool {
        match &self.cursors {
            Some(cursors) => cursors.next().is_some(),
            None => self.has_more,
        }
    }

    pub fn page_url(&self, page: u32) -> String {
        self.url_for(&self.query_at(page), None)
    }

    pub fn previous_url(&self) -> Option<String> {
        if !self.has_previous_page() {
            return None;
        }
        match &self.cursors {
            Some(cursors) => Some(self.cursor_url(cursors.previous())),
            None => Some(self.page_url(self.query.page().saturating_sub(1).max(1))),
        }
    }

    /// 下一页从已经加载到的最后一页之后算起，「加载更多」追加过的页不会再出现一次。
    pub fn next_url(&self) -> Option<String> {
        if !self.has_next_page() {
            return None;
        }
        match &self.cursors {
            Some(cursors) => Some(self.cursor_url(cursors.next())),
            None => Some(self.page_url(self.through.saturating_add(1))),
        }
    }

    /// 「加载更多」的地址：进度加一页；已经连续加载了 `MAX_MORE_PAGES` 页时跳到下一页。
    pub fn more_url(&self) -> Option<String> {
        if self.cursors.is_some() || !self.has_next_page() {
            return self.next_url();
        }
        let next = self.through.max(self.query.page()).saturating_add(1);
        if next.saturating_sub(self.query.page()) >= MAX_MORE_PAGES {
            return Some(self.page_url(next));
        }
        Some(self.url_for(&self.query, Some(next)))
    }

    /// 当前状态自己的地址。重试链接用它：导航回同一地址会重新 mount 并取数。
    pub fn current_url(&self) -> String {
        let loaded_more = self.paging == ListPaging::LoadMore && self.through > self.query.page();
        self.url_for(&self.query, loaded_more.then_some(self.through))
    }

    fn cursor_url(&self, token: Option<&str>) -> String {
        let mut query = self.query.clone();
        query.set_cursor(token.map(str::to_string));
        self.url_for(&query, None)
    }

    /// 其他列表、表格与未知键原样保留；进度键为空时从地址里删掉。
    fn url_for(&self, query: &TableQuery, through: Option<u32>) -> String {
        let encoded = self.url.encode(&self.location_query, query, &self.defaults);
        let more = through.map(|page| page.to_string()).unwrap_or_default();
        query::location(
            &self.path,
            &query::replace_value(&encoded, &self.more_key(), &more),
        )
    }

    pub(super) fn more_key(&self) -> String {
        self.url.key(KEY_MORE)
    }
}
