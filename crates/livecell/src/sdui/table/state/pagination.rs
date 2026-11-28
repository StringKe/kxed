use super::{LoadStatus, TableState};

impl TableState {
    /// 页码模式下取回的总数说明当前页已越界时给出最后一页：删掉末页唯一一行或打开过期的深链接后，表格回到仍有数据的页，而不是停在空页上。游标模式下 `total_pages` 为 None，不回退。
    pub(super) fn overflowed_last_page(&self) -> Option<u32> {
        if !matches!(self.status, LoadStatus::Ready) {
            return None;
        }
        self.total_pages().filter(|&last| self.query.page() > last)
    }

    pub fn total_pages(&self) -> Option<u32> {
        if self.query.uses_cursor() {
            None
        } else {
            self.snapshot.page_count(self.query.per_page())
        }
    }

    /// 数据源报告的符合条件的记录总数；游标分页或数据源不数总数时为 None。
    pub fn total_records(&self) -> Option<u64> {
        self.snapshot.total()
    }

    pub fn has_previous_page(&self) -> bool {
        if self.query.uses_cursor() {
            self.snapshot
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
        let mut query = self.query.clone();
        query.set_cursor(token.map(str::to_string));
        self.url_for(&query)
    }

    pub fn previous_url(&self) -> Option<String> {
        if !self.has_previous_page() {
            return None;
        }
        if self.query.uses_cursor() {
            Some(self.cursor_url(self.snapshot.cursors()?.previous()))
        } else {
            Some(self.page_url(self.query.page().saturating_sub(1).max(1)))
        }
    }

    pub fn next_url(&self) -> Option<String> {
        if !self.has_next_page() {
            return None;
        }
        if self.query.uses_cursor() {
            Some(self.cursor_url(self.snapshot.cursors()?.next()))
        } else {
            Some(self.page_url(self.query.page().saturating_add(1)))
        }
    }
}
