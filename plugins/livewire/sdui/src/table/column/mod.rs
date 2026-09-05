//! 列：列类型、对齐、取值与单元格渲染。列不复用 `Field`，因为字段 chrome 是纵向表单
//! 外壳，而列的 label 属于 `<th>` 且每列只出现一次，硬套会产出错误的 DOM。

mod builders;
mod chrome;
mod display;
mod editable;
mod prepared;

pub use crate::value::cell_text;
pub use builders::{column_builders, column_edit_builders, column_link_builders};
pub use chrome::{escape_segment, unescape_segment, Column, ColumnAlign, EDIT_SEGMENT};
pub use display::{ColorColumn, IconColumn, ImageColumn, TextColumn};
pub use editable::{
    CheckboxColumn, ColumnEdit, ColumnOption, SelectColumn, TextInputColumn, ToggleColumn,
};
pub use prepared::{PreparedColumn, RecordLink};

use crate::Html;

/// 一列的合同：交出 chrome 供表头与单元格外壳使用，再按行渲染单元格内容。
/// 第三方列实现它就能与内置列混排，主题槽位用 `ElementKind::new` 自行声明，
/// 链式 builder 用 `column_builders!` 生成。
pub trait TableColumn: Send + Sync + 'static {
    fn column(&self) -> &Column;

    fn cell(&self, cell: &PreparedColumn<'_>) -> Html;
}
