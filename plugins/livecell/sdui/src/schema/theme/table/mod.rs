//! 表格域槽位：表体、工具栏、分页与列工具。

mod column;

use super::kind::ElementKind;

impl ElementKind {
    pub const TABLE_WRAP: Self = Self::new("kxed-table-wrap");
    pub const TABLE: Self = Self::new("kxed-table");
    pub const TABLE_TOOLBAR: Self = Self::new("kxed-table-toolbar");
    pub const TABLE_SEARCH: Self = Self::new("kxed-table-search");
    pub const TABLE_HEAD: Self = Self::new("kxed-table-head");
    pub const TABLE_HEADER_CELL: Self = Self::new("kxed-table-header-cell");
    pub const TABLE_SORT: Self = Self::new("kxed-table-sort");
    pub const TABLE_BODY: Self = Self::new("kxed-table-body");
    pub const TABLE_ROW: Self = Self::new("kxed-table-row");
    pub const TABLE_CELL: Self = Self::new("kxed-table-cell");
    pub const TABLE_ROW_ACTIONS: Self = Self::new("kxed-table-row-actions");
    pub const TABLE_SWATCH: Self = Self::new("kxed-table-swatch");
    pub const TABLE_EMPTY: Self = Self::new("kxed-table-empty");
    /// 空态与读取失败里的动作区，按钮保持自身档位，不取行内操作的 compact 高度。
    pub const TABLE_STATE_ACTIONS: Self = Self::new("kxed-table-state-actions");
    pub const TABLE_ERROR: Self = Self::new("kxed-table-error");
    pub const TABLE_PAGINATION: Self = Self::new("kxed-table-pagination");
}

/// 表格扩展槽位：汇总行、分组表头、列显隐、筛选面板与拖拽把手。summary 与 group header 都是 `<tr>` 语义，与数据行同处一个 `<tbody>`，因此它们的 class 只改视觉不改表格结构。
impl ElementKind {
    pub const TABLE_SUMMARY: Self = Self::new("kxed-table-summary");
    pub const TABLE_SUMMARY_CELL: Self = Self::new("kxed-table-summary-cell");
    pub const TABLE_GROUP_HEADER: Self = Self::new("kxed-table-group-header");
    pub const TABLE_COLUMN_TOGGLE: Self = Self::new("kxed-table-column-toggle");
    pub const TABLE_FILTER_PANEL: Self = Self::new("kxed-table-filter-panel");
    pub const TABLE_FILTER_INDICATOR: Self = Self::new("kxed-table-filter-indicator");
    pub const TABLE_REORDER_HANDLE: Self = Self::new("kxed-table-reorder-handle");
    pub const TABLE_DESCRIPTION: Self = Self::new("kxed-table-description");
}

/// 表格视图槽位：树形展开按钮、展开区、加载骨架与无权限态。
impl ElementKind {
    pub const TABLE_TREE_TOGGLE: Self = Self::new("kxed-table-tree-toggle");
    pub const TABLE_EXPANDED_ROW: Self = Self::new("kxed-table-expanded-row");
    pub const TABLE_EXPANDED_CELL: Self = Self::new("kxed-table-expanded-cell");
    pub const TABLE_SKELETON: Self = Self::new("kxed-table-skeleton");
    pub const TABLE_FORBIDDEN: Self = Self::new("kxed-table-forbidden");
}
