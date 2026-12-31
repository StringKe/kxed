//! 多币种金额表格列：接收 `{"INR": 12000, "USD": 500}` 币种映射，严格按币种分别格式化展示，绝不跨币种相加。

use super::builders::{column_builders, column_link_builders};
use super::chrome::{Column, ColumnAlign};
use super::decorate::column_style;
use super::prepared::PreparedColumn;
use super::{ExportText, TableColumn};
use crate::sdui::display::{MultiMoneyDisplay, render_empty};
use crate::sdui::schema::{Closure, ElementKind, IntoClosure};
use crate::sdui::{Assets, Lazy, RenderSink};
use std::sync::{Arc, RwLock};

/// 多币种金额列：按币种独立解析与格式化（零 `f64`），跨币种绝不混算。
pub struct MultiMoneyColumn {
    column: Column,
    display: Arc<RwLock<MultiMoneyDisplay>>,
}

impl MultiMoneyColumn {
    pub fn make(name: impl Into<String>) -> Self {
        let mut column = Column::new(name, ElementKind::TABLE_CELL);
        column.align = ColumnAlign::End;
        column
            .extra_classes
            .push(Closure::value("kxed-table-number".to_string()));
        column.assets = Assets::default().styles([column_style()]);
        Self {
            column,
            display: Arc::new(RwLock::new(MultiMoneyDisplay::default())),
        }
    }

    /// 显式输出正负号（正数带 `+`，负数带 `-`，零无符号）。
    pub fn signed(self) -> Self {
        self.display
            .write()
            .expect("multi money display lock")
            .signed = true;
        self
    }

    /// 开启盈亏语义色（正盈绿 `--kxed-success-text`、负亏红 `--kxed-danger-text`、零中性 `--kxed-muted`）。
    pub fn colored(self) -> Self {
        self.display
            .write()
            .expect("multi money display lock")
            .colored = true;
        self
    }

    /// 盈亏语义组合别名（`signed().colored()`）。
    pub fn pnl(self) -> Self {
        self.signed().colored()
    }

    /// 以 ISO 币种代码替代符号展示（如 `USD 5.00`）。
    pub fn with_code(self) -> Self {
        self.display
            .write()
            .expect("multi money display lock")
            .show_code = true;
        self
    }

    /// 改按主单位十进制字符串无损解析（默认按最小货币单位整数解析）。
    pub fn major_units(self) -> Self {
        self.display
            .write()
            .expect("multi money display lock")
            .minor_units = false;
        self
    }

    /// 单个币种金额为 0 时显示的占位文案。
    pub fn zero_placeholder(self, placeholder: impl IntoClosure<String>) -> Self {
        self.display
            .write()
            .expect("multi money display lock")
            .zero_placeholder = Some(placeholder.into_closure());
        self
    }

    /// 隐藏金额严格为 0 的币种项；所有项都为 0 时回落到列的 `placeholder`。
    pub fn without_zero(self) -> Self {
        self.display
            .write()
            .expect("multi money display lock")
            .hide_zero = true;
        self
    }

    /// 纵向分行堆叠各币种金额（默认按可用宽度横向折行排布）。
    pub fn stacked(self) -> Self {
        self.display
            .write()
            .expect("multi money display lock")
            .stacked = true;
        self
    }

    /// 汇总行格式化：按币种分别格式化并用 `" / "` 连接，绝不跨币种相加；Fly 后台里一种币种一行。
    pub fn summarize(mut self) -> Self {
        let name = self.column.name.clone();
        let display = Arc::clone(&self.display);
        let parts = Closure::new(move |ctx| {
            display
                .read()
                .expect("multi money display lock")
                .summary_parts(ctx, &name)
        });
        self.column.summary_parts = Some(parts.clone());
        self.column.summary = Some(Closure::new(move |ctx| parts.get(ctx).join(" / ")));
        self
    }
}

impl TableColumn for MultiMoneyColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        let display = self.display.read().expect("multi money display lock");
        let items = display.resolve_items(cell.ctx(), cell.value());
        if items.is_empty() {
            if cell.render_empty_link("", sink) {
                return;
            }
            render_empty(&cell.column().placeholder.get(cell.ctx()), sink);
            return;
        }
        cell.decorated(
            Lazy(|sink: &mut RenderSink<'_>| {
                display.render_items(&items, false, sink);
            }),
            sink,
        );
    }

    fn export_text(&self) -> Option<ExportText> {
        let display = self
            .display
            .read()
            .expect("multi money display lock")
            .clone();
        Some(Box::new(move |_, value| display.export_text(value)))
    }
}

column_builders!(MultiMoneyColumn, custom_summarize);
column_link_builders!(MultiMoneyColumn);
