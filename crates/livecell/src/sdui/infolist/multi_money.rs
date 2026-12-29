//! 详情页 Infolist 多币种金额条目：接收 `{"INR": 12000, "USD": 500}` 币种映射，严格按币种分别格式化展示，绝不跨币种相加。

use super::InfolistEntry;
use super::builders::entry_builders;
use super::chrome::{Entry, PreparedEntry};
use crate::sdui::display::MultiMoneyDisplay;
use crate::sdui::schema::{ElementKind, IntoClosure};
use crate::sdui::table::column_style;
use crate::sdui::{Assets, RenderSink};

/// 详情页多币种金额条目：与 `MultiMoneyColumn` 共享零 `f64` 逐币种解析与格式化语义，绝不跨币种相加。
pub struct MultiMoneyEntry {
    entry: Entry,
    display: MultiMoneyDisplay,
}

impl MultiMoneyEntry {
    pub fn make(name: impl Into<String>) -> Self {
        let mut entry = Entry::new(name, ElementKind::INFOLIST_ENTRY_VALUE);
        entry.assets = Assets::default().styles([column_style()]);
        Self {
            entry,
            display: MultiMoneyDisplay::default(),
        }
    }

    /// 显式输出正负号（正数带 `+`，负数带 `-`，零无符号）。
    pub fn signed(mut self) -> Self {
        self.display.signed = true;
        self
    }

    /// 开启盈亏语义色（正盈绿 `--kxed-success-text`、负亏红 `--kxed-danger-text`、零中性 `--kxed-muted`）。
    pub fn colored(mut self) -> Self {
        self.display.colored = true;
        self
    }

    /// 盈亏语义组合别名（`signed().colored()`）。
    pub fn pnl(self) -> Self {
        self.signed().colored()
    }

    /// 以 ISO 币种代码替代符号展示（如 `USD 5.00`）。
    pub fn with_code(mut self) -> Self {
        self.display.show_code = true;
        self
    }

    /// 改按主单位十进制字符串无损解析（默认按最小货币单位整数解析）。
    pub fn major_units(mut self) -> Self {
        self.display.minor_units = false;
        self
    }

    /// 单个币种金额为 0 时显示的占位文案。
    pub fn zero_placeholder(mut self, placeholder: impl IntoClosure<String>) -> Self {
        self.display.zero_placeholder = Some(placeholder.into_closure());
        self
    }

    /// 隐藏金额严格为 0 的币种项；所有项都为 0 时回落到条目的 `placeholder`。
    pub fn without_zero(mut self) -> Self {
        self.display.hide_zero = true;
        self
    }

    /// 纵向分行堆叠各币种金额（默认按可用宽度横向折行排布）。
    pub fn stacked(mut self) -> Self {
        self.display.stacked = true;
        self
    }
}

impl InfolistEntry for MultiMoneyEntry {
    fn entry(&self) -> &Entry {
        &self.entry
    }

    fn value(&self, prepared: &PreparedEntry<'_>, sink: &mut RenderSink<'_>) {
        let resolved = prepared.resolved();
        let items = self
            .display
            .resolve_items(prepared.ctx(), resolved.as_deref());
        if items.is_empty() {
            prepared.placeholder(sink);
            return;
        }
        self.display.render_items(&items, true, sink);
    }
}

entry_builders!(MultiMoneyEntry);
