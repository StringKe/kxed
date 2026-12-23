//! JSON 表格列：单元格里放一棵默认收起的只读树。它是普通 `TableColumn` 实现，与内置列混排，取值与转义规则和 `render_json` 完全相同。

use super::render::render_json_in;
use super::JsonView;
use crate::sdui::schema::ElementKind;
use crate::sdui::table::column::{Column, PreparedColumn, TableColumn};
use crate::sdui::RenderSink;

pub struct JsonColumn {
    column: Column,
    view: JsonView,
}

impl JsonColumn {
    /// 单元格空间有限，默认只写到第 4 层、每层 20 项，并且整棵树收起。
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            column: Column::new(name, ElementKind::TABLE_CELL),
            view: JsonView::make()
                .max_depth(4)
                .max_items(20)
                .max_nodes(100)
                .expand_depth(0),
        }
    }

    /// 换掉截断预算与文案。
    pub fn view(mut self, view: JsonView) -> Self {
        self.view = view;
        self
    }
}

impl TableColumn for JsonColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        match cell.value() {
            None | Some(serde_json::Value::Null) => {
                if !cell.render_empty_link("", sink) {
                    sink.buf.push_escaped(&cell.text());
                }
            }
            Some(value) => render_json_in(value, &self.view, cell.ctx(), sink),
        }
    }
}

crate::sdui::column_builders!(JsonColumn);
