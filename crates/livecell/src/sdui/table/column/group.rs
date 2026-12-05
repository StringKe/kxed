//! 多级表头分组：将多列归到同一个表头分组下，渲染两级 `<thead>`（`colspan` / `rowspan` 自动对齐，兼容固定列与排序列）。

use super::{ColumnAlign, TableColumn};
use crate::sdui::schema::{Closure, IntoClosure};

/// 多级表头的分组声明。组内列仍按普通列参与能力声明、单元格渲染、固定列与汇总。
pub struct ColumnGroup {
    label: Closure<String>,
    columns: Vec<Box<dyn TableColumn>>,
    align: Option<ColumnAlign>,
}

impl ColumnGroup {
    pub fn make(label: impl IntoClosure<String>) -> Self {
        Self {
            label: label.into_closure(),
            columns: Vec::new(),
            align: None,
        }
    }

    pub fn column(mut self, column: impl TableColumn) -> Self {
        self.columns.push(Box::new(column));
        self
    }

    pub fn columns<C: TableColumn>(mut self, columns: impl IntoIterator<Item = C>) -> Self {
        self.columns.extend(
            columns
                .into_iter()
                .map(|column| Box::new(column) as Box<dyn TableColumn>),
        );
        self
    }

    pub fn align(mut self, align: ColumnAlign) -> Self {
        self.align = Some(align);
        self
    }

    pub(crate) fn into_parts(
        self,
    ) -> (
        Closure<String>,
        Option<ColumnAlign>,
        Vec<Box<dyn TableColumn>>,
    ) {
        (self.label, self.align, self.columns)
    }
}

/// 表格内已登记的表头分组元数据，按列名关联可见列。
pub(crate) struct ColumnGroupMeta {
    pub label: Closure<String>,
    pub align: Option<ColumnAlign>,
    pub columns: Vec<String>,
}
