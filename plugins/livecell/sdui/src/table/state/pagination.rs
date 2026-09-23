use super::TableState;

impl TableState {
    pub fn total_pages(&self) -> Option<u32> {
        if self.query.uses_cursor() {
            None
        } else {
            self.snapshot.page_count(self.query.per_page())
        }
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
