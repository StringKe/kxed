use super::ListPage;
use super::presentation::tree_defaults;
use crate::fly::panel::PanelDefaults;
use crate::fly::resource::ResourceContract;
use crate::sdui::table::{SortDirection, TableQuery, TableSort};

impl<R: ResourceContract> ListPage<R> {
    pub(super) fn sync_panel_defaults(&mut self) {
        let effective = PanelDefaults::current().apply_to_table_query_for_capabilities(
            self.base_defaults.clone(),
            self.table.capabilities(),
        );
        self.table.set_defaults(effective);
    }

    /// 表格查询的初始值，必须在 mount 之前设好：URL 上的筛选值按它回解形状。
    pub fn defaults(mut self, defaults: TableQuery) -> Self {
        self.base_defaults = tree_defaults::<R>(defaults);
        self.sync_panel_defaults();
        self
    }

    pub fn default_sort(mut self, column: impl Into<String>, direction: SortDirection) -> Self {
        let column = column.into();
        let trimmed = column.trim();
        if !trimmed.is_empty() {
            self.base_defaults
                .set_sort(Some(TableSort::new(trimmed, direction)));
            self.sync_panel_defaults();
        }
        self
    }

    pub fn default_sort_asc(self, column: impl Into<String>) -> Self {
        self.default_sort(column, SortDirection::Ascending)
    }

    pub fn default_sort_desc(self, column: impl Into<String>) -> Self {
        self.default_sort(column, SortDirection::Descending)
    }

    /// 显式禁用当前列表页的默认排序，忽略 `PanelDefaults` 的全站默认排序。
    pub fn without_default_sort(mut self) -> Self {
        self.base_defaults = self.base_defaults.without_default_sort();
        self.sync_panel_defaults();
        self
    }
}
