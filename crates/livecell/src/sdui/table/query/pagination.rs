use super::TableQuery;

/// 分页计数策略：`Standard` 统计总数并渲染页码窗口；`Simple` 跳过 `COUNT(*)`，仅渲染上一页/下一页（适配 TiDB 等超大表）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PaginationMode {
    #[default]
    Standard,
    Simple,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TablePagination {
    Page(u32),
    Cursor(Option<String>),
}

impl TableQuery {
    pub const fn pagination(&self) -> &TablePagination {
        &self.pagination
    }

    pub const fn pagination_mode(&self) -> PaginationMode {
        self.pagination_mode
    }

    pub const fn is_simple_pagination(&self) -> bool {
        matches!(self.pagination_mode, PaginationMode::Simple)
    }

    pub fn set_pagination_mode(&mut self, mode: PaginationMode) {
        self.pagination_mode = mode;
    }

    pub fn with_pagination_mode(mut self, mode: PaginationMode) -> Self {
        self.pagination_mode = mode;
        self
    }

    /// 启用简单分页：跳过 `COUNT(*)`，仅渲染上一页与下一页。
    pub fn simple_pagination(mut self) -> Self {
        self.pagination_mode = PaginationMode::Simple;
        self
    }

    pub const fn uses_cursor(&self) -> bool {
        matches!(self.pagination, TablePagination::Cursor(_))
    }

    pub fn cursor(&self) -> Option<&str> {
        match &self.pagination {
            TablePagination::Cursor(token) => token.as_deref(),
            TablePagination::Page(_) => None,
        }
    }

    /// 首次游标查询没有边界，数据源据此返回首批记录与可继续请求的游标。
    pub fn cursor_pagination(mut self) -> Self {
        self.pagination = TablePagination::Cursor(None);
        self.cursor_page = 1;
        self
    }

    /// 换游标后序号回到第 1 页；翻页时由 [`Self::set_cursor_page`] 接着写入序号。
    pub fn set_cursor(&mut self, token: Option<String>) {
        self.pagination = TablePagination::Cursor(token.filter(|token| !token.is_empty()));
        self.cursor_page = 1;
    }

    /// 游标模式下当前是第几页。游标只描述边界，序号由翻页链接逐页加减得到，数据在翻页间增删时只是近似值；没有游标时恒为 1。
    pub const fn cursor_page(&self) -> u32 {
        match self.pagination {
            TablePagination::Cursor(Some(_)) => self.cursor_page,
            _ => 1,
        }
    }

    /// 首页（没有游标）不记序号，地址里多余的 `page` 不会让两个同样的首页查询不相等。
    pub fn set_cursor_page(&mut self, page: u32) {
        self.cursor_page = match self.pagination {
            TablePagination::Cursor(Some(_)) => page.max(1),
            _ => 1,
        };
    }

    pub const fn page(&self) -> u32 {
        match self.pagination {
            TablePagination::Page(page) => page,
            TablePagination::Cursor(_) => 1,
        }
    }

    /// 页码模式才有 offset；游标数据源必须依据 `cursor` 构造边界条件。
    pub const fn offset(&self) -> u64 {
        (self.page().saturating_sub(1) as u64).saturating_mul(self.per_page as u64)
    }

    pub fn set_page(&mut self, page: u32) {
        self.pagination = TablePagination::Page(page.max(1));
    }

    pub(super) fn reset_pagination(&mut self) {
        self.cursor_page = 1;
        self.pagination = match self.pagination {
            TablePagination::Page(_) => TablePagination::Page(1),
            TablePagination::Cursor(_) => TablePagination::Cursor(None),
        };
    }
}
