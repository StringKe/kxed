//! 一次表格渲染共享的只读帧上下文与可见列排序逻辑。

use super::fixed;
use super::precompute::{ColumnRenderMeta, RowTemplates};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::table::column::{Column, ColumnFixed, RowActionBindings, TableColumn};
use crate::sdui::table::component::Table;
use crate::sdui::table::query::TableDensity;
use crate::sdui::table::state::{RowCheckState, TableState};
use crate::sdui::table::url::SortUrlTemplate;
use fnv::FnvHashMap;
use std::collections::HashSet;

/// 一次渲染共享的只读上下文。
pub(in crate::sdui::table) struct Frame<'a> {
    pub table: &'a Table,
    pub state: &'a TableState,
    pub ctx: ClosureCtx<'a>,
    pub columns: Vec<&'a dyn TableColumn>,
    pub col_meta: Vec<ColumnRenderMeta>,
    pub selected: Vec<String>,
    pub check_states: FnvHashMap<&'a str, RowCheckState>,
    pub loaded_count: usize,
    pub all_selected: bool,
    pub any_selected: bool,
    /// 刚新增、需要高亮一次的行 key。
    pub added: HashSet<String>,
    /// 本表在 field store 里的命名空间，行内编辑路径以它为前缀。
    pub field_root: String,
    pub selected_target: String,
    pub expanded_target: String,
    pub details_target: String,
    pub tree_indent: &'a str,
    pub tree: bool,
    pub reorderable: bool,
    pub(in crate::sdui::table::render) fixed: fixed::FixedLayout,
    pub stack_title: Option<usize>,
    pub header_labels: Vec<String>,
    pub(in crate::sdui::table::render) sort_urls: Option<SortUrlTemplate>,
    pub(in crate::sdui::table::render) row_labels: fixed::RowLabels,
    pub(in crate::sdui::table::render) row_templates: RowTemplates,
}

impl Frame<'_> {
    /// 表格总列数，空态与错误态的 colspan 用它铺满整行。
    pub fn span(&self) -> u32 {
        u32::try_from(self.columns.len())
            .unwrap_or(u32::MAX)
            .saturating_add(self.leading())
            .saturating_add(u32::from(self.table.rows.actions.is_some()))
    }

    /// 数据列之前还有几列：拖拽把手、展开按钮与行选择各占一列，按这个顺序排列。
    pub fn leading(&self) -> u32 {
        u32::from(self.table.rows.selectable)
            + u32::from(self.reorderable)
            + u32::from(self.is_expandable())
    }

    /// 标题列的位置：整行链接落在它上面，堆叠成卡片时它做标题。
    pub fn stack_title(&self) -> Option<usize> {
        self.stack_title
    }

    pub fn header_label(&self, position: usize) -> &str {
        self.header_labels.get(position).map_or("", String::as_str)
    }

    pub fn is_expandable(&self) -> bool {
        self.table.view.expand.is_some()
    }

    /// 本表是否有任何一列声明了汇总。没有的话连 `<tfoot>` 都不出现。
    pub fn has_summary(&self) -> bool {
        self.columns
            .iter()
            .any(|column| column.column().summary.is_some())
    }

    pub fn density(&self) -> TableDensity {
        self.state
            .query()
            .density()
            .unwrap_or(self.table.view.density)
    }

    pub fn row_action_bindings(&self) -> Option<&dyn RowActionBindings> {
        self.table.rows.row_action_bindings.as_deref()
    }
}

/// 这一次渲染要出现哪些列：先看列自己的 `visible`，再看列显隐开关，最后按列设置的顺序排列，起始侧固定列排到最前、末尾侧固定列排到最后。`visible` 的求值上下文是表级而不是行级。
pub(in crate::sdui::table) fn visible_columns<'a>(
    table: &'a Table,
    ctx: &ClosureCtx<'_>,
) -> Vec<&'a dyn TableColumn> {
    let tab_columns = table
        .toolbar
        .tabs
        .active(table.state.query().tab())
        .and_then(|tab| tab.column_names());
    let mut columns: Vec<&'a dyn TableColumn> = table
        .columns
        .iter()
        .map(|column| &**column)
        .filter(|column: &&dyn TableColumn| {
            let chrome = column.column();
            let in_tab =
                tab_columns.is_none_or(|allowed| allowed.iter().any(|name| name == &chrome.name));
            in_tab && chrome.visible.get(ctx) && toggled_on(table, chrome)
        })
        .collect();
    if let Some(order) = table.state.query().column_order() {
        let rank = |name: &str| {
            order
                .iter()
                .position(|item| item == name)
                .unwrap_or(order.len())
        };
        columns.sort_by_key(|column| rank(&column.column().name));
    } else if let Some(tab_order) = tab_columns {
        let rank = |name: &str| {
            tab_order
                .iter()
                .position(|item| item == name)
                .unwrap_or(tab_order.len())
        };
        columns.sort_by_key(|column| rank(&column.column().name));
    }
    columns.sort_by_key(|column| {
        let chrome = column.column();
        let pin = match table.state.query().pinned_column(&chrome.name) {
            Some(override_pin) => override_pin,
            None => chrome.fixed,
        };
        match pin {
            Some(ColumnFixed::Start) => 0,
            None => 1,
            Some(ColumnFixed::End) => 2,
        }
    });
    columns
}

pub(in crate::sdui::table) fn toggled_on(table: &Table, column: &Column) -> bool {
    column.always_visible
        || table
            .state
            .query()
            .is_column_visible(&column.name, column.hidden_by_default)
}
