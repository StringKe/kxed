//! 由表单 schema 派生的表格列，供列表列与表单字段一一对应的产品省去重复声明。

use super::Table;
use crate::sdui::schema::derived::plain_fields;
use crate::sdui::schema::IntoSchema;
use crate::sdui::table::column::TextColumn;
use crate::sdui::table::state::TableState;

impl Table {
    /// 表单的每个顶层字段渲染成一列文本，label 沿用字段声明，敏感字段不成列。
    pub fn from_schema(state: &TableState, schema: impl IntoSchema) -> Self {
        let columns = plain_fields(schema.into_schema()).into_iter().map(|entry| {
            let column = TextColumn::make(entry.name);
            match entry.field.label {
                Some(label) => column.label(label),
                None => column,
            }
        });
        Self::make(state).columns(columns)
    }
}
