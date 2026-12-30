//! 金额表格列：强制 `tabular-nums` 等宽右对齐、千分位、静态或动态币种、可选正负号与 WCAG AA 盈亏语义色，零 `f64`。

use super::builders::{column_builders, column_link_builders};
use super::chrome::{Column, ColumnAlign};
use super::decorate::column_style;
use super::prepared::PreparedColumn;
use super::{ExportText, TableColumn};
use crate::sdui::display::MoneyDisplay;
use crate::sdui::schema::{Closure, ElementKind, IntoClosure};
use crate::sdui::{Assets, RenderSink};
use kxed_utils::money::Currency;
use std::sync::{Arc, RwLock};

/// 表格金额列：默认按最小货币单位整数解析并右对齐等宽渲染，跨币种汇总不混算。
pub struct MoneyColumn {
    column: Column,
    display: Arc<RwLock<MoneyDisplay>>,
}

impl MoneyColumn {
    pub fn make(name: impl Into<String>) -> Self {
        let mut column = Column::new(name, ElementKind::TABLE_CELL);
        column.align = ColumnAlign::End;
        column
            .extra_classes
            .push(Closure::value("kxed-table-number".to_string()));
        column.assets = Assets::default().styles([column_style()]);
        Self {
            column,
            display: Arc::new(RwLock::new(MoneyDisplay::default())),
        }
    }

    /// 指定静态币种（如 `Currency::from_static("USD")`）；与 `currency_field` 同时设置时作为未知币种的兜底币种。
    pub fn currency(self, currency: Currency) -> Self {
        self.display.write().expect("money display lock").currency = Some(currency);
        self
    }

    /// 动态读取同行记录中的币种代码字段（如 `"currency"`），经 `Currency::custom` 安全解析。
    pub fn currency_field(self, field_name: impl Into<String>) -> Self {
        self.display
            .write()
            .expect("money display lock")
            .currency_field = Some(field_name.into());
        self
    }

    /// 显式输出正负号（正数带 `+`，负数带 `-`，零无符号）。
    pub fn signed(self) -> Self {
        self.display.write().expect("money display lock").signed = true;
        self
    }

    /// 开启盈亏语义色（正盈绿 `--kxed-success-text`、负亏红 `--kxed-danger-text`、零中性 `--kxed-muted`）。
    pub fn colored(self) -> Self {
        self.display.write().expect("money display lock").colored = true;
        self
    }

    /// `colored()` 的业务语义别名，用于盈亏（PnL）列。
    pub fn pnl(self) -> Self {
        self.signed().colored()
    }

    /// 以 ISO 币种代码替代符号展示（如 `USD 1,234.56`）。
    pub fn with_code(self) -> Self {
        self.display.write().expect("money display lock").show_code = true;
        self
    }

    /// 改按主单位十进制字符串无损解析（默认按最小货币单位整数解析）。
    pub fn major_units(self) -> Self {
        self.display
            .write()
            .expect("money display lock")
            .minor_units = false;
        self
    }

    /// 指定本列最小货币单位的小数位数（`currency_field` 的每一行同样适用），超过 [`Currency::MAX_DECIMALS`] 时 panic。
    /// 只影响显示与导出：`MoneyInput` 的 `currency_field` 命中时按币种位数换算，动态币种的账本用
    /// [`Currency::register_decimals`]。
    pub fn scale(self, scale: u8) -> Self {
        assert!(scale <= Currency::MAX_DECIMALS, "money scale out of range");
        self.display.write().expect("money display lock").scale = Some(scale);
        self
    }

    /// 金额严格为 0 时显示的占位文案（如 `"-"` 或 `"—"`），替代 `$0.00`。
    pub fn zero_placeholder(self, placeholder: impl IntoClosure<String>) -> Self {
        self.display
            .write()
            .expect("money display lock")
            .zero_placeholder = Some(placeholder.into_closure());
        self
    }

    /// 汇总行格式化：支持 `i128` 大额防溢出；动态多币种表仅在汇总行明确携带单一合法币种时渲染，杜绝跨币种混算。
    pub fn summarize(mut self) -> Self {
        let name = self.column.name.clone();
        let display = Arc::clone(&self.display);
        self.column.summary = Some(Closure::new(move |ctx| {
            display
                .read()
                .expect("money display lock")
                .format_summary(ctx, &name)
        }));
        self
    }
}

impl TableColumn for MoneyColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        let display = self.display.read().expect("money display lock");
        let amount = display.value_view(cell.ctx(), cell.value(), |text| cell.decorated_text(text));
        if amount.is_none() && cell.render_empty_link(&cell.state(), sink) {
            return;
        }
        let fallback = amount.is_none().then(|| cell.display_text());
        cell.decorated((amount, fallback), sink);
    }

    fn export_text(&self) -> Option<ExportText> {
        let display = self.display.read().expect("money display lock").clone();
        Some(Box::new(move |record, value| {
            display.export_text(record, value)
        }))
    }
}

column_builders!(MoneyColumn, custom_summarize);
column_link_builders!(MoneyColumn);
