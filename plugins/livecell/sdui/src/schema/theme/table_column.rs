//! 列装饰与展示型列的槽位：单元格图标、药丸、进度条与星级。
//! 它们的样式随列一起发布（`table/column` 的 `column_style`），不进页面基础样式表，
//! 没用到这些列的表格因此不必下载这份 CSS。

use super::kind::ElementKind;

impl ElementKind {
    pub const TABLE_CELL_ICON: Self = Self::new("kxed-table-cell-icon");
    pub const TABLE_BADGE: Self = Self::new("kxed-table-badge");
    pub const TABLE_PROGRESS: Self = Self::new("kxed-table-progress");
    pub const TABLE_PROGRESS_BAR: Self = Self::new("kxed-table-progress-bar");
    pub const TABLE_PROGRESS_VALUE: Self = Self::new("kxed-table-progress-value");
    pub const TABLE_RATING: Self = Self::new("kxed-table-rating");
    pub const TABLE_RATING_STAR: Self = Self::new("kxed-table-rating-star");
}
