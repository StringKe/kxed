use super::{LoadStatus, TableState};

impl TableState {
    /// 页码模式下当前页越界或末页被清空时给出回退页码：有总数时回最后一页，无总数（Simple）时回上一页。游标模式不回退。
    pub(super) fn overflowed_last_page(&self) -> Option<u32> {
        if !matches!(self.status, LoadStatus::Ready) || self.query.uses_cursor() {
            return None;
        }
        if let Some(last) = self.total_pages() {
            return (self.query.page() > last).then_some(last);
        }
        (self.query.is_simple_pagination() && self.query.page() > 1 && self.snapshot.is_empty())
            .then(|| self.query.page().saturating_sub(1))
    }

    pub fn total_pages(&self) -> Option<u32> {
        if self.query.uses_cursor() || self.query.is_simple_pagination() {
            None
        } else {
            self.snapshot.page_count(self.query.per_page())
        }
    }

    /// 数据源报告的符合条件的记录总数；游标分页、Simple 分页或数据源不数总数时为 None。
    pub fn total_records(&self) -> Option<u64> {
        if self.query.is_simple_pagination() {
            None
        } else {
            self.snapshot.total()
        }
    }

    pub fn has_previous_page(&self) -> bool {
        if self.query.uses_cursor() {
            // shortcut: 数据源不给上一页游标时，非首页的「上一页」回到首页；数据源提供 previous 游标后即按游标逐页回退。
            self.query.cursor().is_some()
                || self
                    .snapshot
                    .cursors()
                    .and_then(|cursors| cursors.previous())
                    .is_some()
        } else {
            self.query.page() > 1
        }
    }

    pub fn has_next_page(&self) -> bool {
        if self.query.uses_cursor() {
            return self
                .snapshot
                .cursors()
                .and_then(|cursors| cursors.next())
                .is_some();
        }
        match self.total_pages() {
            Some(total) => self.query.page() < total,
            None => self.snapshot.has_more(),
        }
    }

    pub fn cursor_url(&self, token: Option<&str>) -> String {
        self.cursor_step_url(token, 1)
    }

    /// 游标翻页链接带上目标页序号，下一页加一、上一页减一，供分页条显示当前页码与条数范围。
    fn cursor_step_url(&self, token: Option<&str>, page: u32) -> String {
        let mut query = self.query.clone();
        query.set_cursor(token.map(str::to_string));
        query.set_cursor_page(page);
        self.url_for(&query)
    }

    pub fn previous_url(&self) -> Option<String> {
        if !self.has_previous_page() {
            return None;
        }
        if self.query.uses_cursor() {
            let page = self.query.cursor_page().saturating_sub(1).max(1);
            Some(self.cursor_step_url(self.snapshot.cursors()?.previous(), page))
        } else {
            Some(self.page_url(self.query.page().saturating_sub(1).max(1)))
        }
    }

    pub fn next_url(&self) -> Option<String> {
        if !self.has_next_page() {
            return None;
        }
        if self.query.uses_cursor() {
            let page = self.query.cursor_page().saturating_add(1);
            Some(self.cursor_step_url(self.snapshot.cursors()?.next(), page))
        } else {
            Some(self.page_url(self.query.page().saturating_add(1)))
        }
    }
}
