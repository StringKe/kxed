//! 自定义合计行：在列聚合之上支持服务端自定义计算闭包或数据行，覆盖加权比率（CPA、失败率等）这类非 SQL 简单聚合场景。

use super::column::ColumnAlign;
use super::records::{Record, RecordPage};
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure};
use std::collections::BTreeMap;
use std::sync::Arc;

/// 服务端自定义合计行计算闭包：读取当前页记录与 `RecordPage`（含全集汇总与总数），返回列名到单元格内容的映射。
pub type SummaryCompute =
    Arc<dyn Fn(&[Record], &RecordPage) -> BTreeMap<String, SummaryCell> + Send + Sync>;

/// 自定义合计行里的单个单元格。
#[derive(Clone)]
pub struct SummaryCell {
    label: Option<Closure<String>>,
    value: Closure<String>,
    align: Option<ColumnAlign>,
}

impl SummaryCell {
    pub fn text(value: impl IntoClosure<String>) -> Self {
        Self {
            label: None,
            value: value.into_closure(),
            align: None,
        }
    }

    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = Some(label.into_closure());
        self
    }

    pub fn align(mut self, align: ColumnAlign) -> Self {
        self.align = Some(align);
        self
    }

    pub fn label_text(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
        self.label.as_ref().map(|label| label.get(ctx))
    }

    pub fn value_text(&self, ctx: &ClosureCtx<'_>) -> String {
        self.value.get(ctx)
    }

    pub const fn alignment(&self) -> Option<ColumnAlign> {
        self.align
    }
}

/// 附加到 `<tfoot>` 的自定义合计行，支持静态数据行与服务端计算闭包混用。
#[derive(Clone)]
pub struct SummaryRow {
    label: Option<Closure<String>>,
    cells: BTreeMap<String, SummaryCell>,
    compute: Option<SummaryCompute>,
}

impl Default for SummaryRow {
    fn default() -> Self {
        Self::new()
    }
}

impl SummaryRow {
    pub fn new() -> Self {
        Self {
            label: None,
            cells: BTreeMap::new(),
            compute: None,
        }
    }

    /// 用静态或预计算好的 `(列名, 显示文本)` 构造一行自定义合计。
    pub fn from_values<K, V>(values: impl IntoIterator<Item = (K, V)>) -> Self
    where
        K: Into<String>,
        V: IntoClosure<String>,
    {
        let mut row = Self::new();
        for (column, value) in values {
            row.cells.insert(column.into(), SummaryCell::text(value));
        }
        row
    }

    /// 用服务端计算闭包构造一行自定义合计（如加权 CPA、失败率）。
    pub fn computed(
        compute: impl Fn(&[Record], &RecordPage) -> BTreeMap<String, SummaryCell>
            + Send
            + Sync
            + 'static,
    ) -> Self {
        Self::new().compute(compute)
    }

    /// 行标题：当首列未显式指定单元格时展示在第一个数据列里。
    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = Some(label.into_closure());
        self
    }

    pub fn cell(mut self, column: impl Into<String>, cell: SummaryCell) -> Self {
        self.cells.insert(column.into(), cell);
        self
    }

    pub fn value(mut self, column: impl Into<String>, value: impl IntoClosure<String>) -> Self {
        self.cells.insert(column.into(), SummaryCell::text(value));
        self
    }

    pub fn compute(
        mut self,
        compute: impl Fn(&[Record], &RecordPage) -> BTreeMap<String, SummaryCell>
            + Send
            + Sync
            + 'static,
    ) -> Self {
        self.compute = Some(Arc::new(compute));
        self
    }

    pub fn row_label(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
        self.label.as_ref().map(|label| label.get(ctx))
    }

    /// 合并静态单元格与闭包计算结果，闭包结果覆盖同名静态列。
    pub fn resolve(&self, records: &[Record], page: &RecordPage) -> BTreeMap<String, SummaryCell> {
        let mut cells = self.cells.clone();
        if let Some(compute) = &self.compute {
            cells.extend(compute(records, page));
        }
        cells
    }
}
