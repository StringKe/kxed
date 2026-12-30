//! 详情页 Infolist 金额条目：与 `MoneyColumn` 保持一致的零 `f64` 解析、千分位、静态/动态币种、正负号与盈亏语义色。

use super::InfolistEntry;
use super::builders::entry_builders;
use super::chrome::{Entry, PreparedEntry};
use crate::sdui::display::MoneyDisplay;
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure};
use crate::sdui::table::column_style;
use crate::sdui::{Assets, RenderSink};
use kxed_utils::money::Currency;

/// 详情页金额条目：默认按最小货币单位整数解析并以 `tabular-nums` 渲染。
pub struct MoneyEntry {
    entry: Entry,
    display: MoneyDisplay,
    prefix: Option<Closure<String>>,
    suffix: Option<Closure<String>>,
}

impl MoneyEntry {
    pub fn make(name: impl Into<String>) -> Self {
        let mut entry = Entry::new(name, ElementKind::INFOLIST_ENTRY_VALUE);
        entry.assets = Assets::default().styles([column_style()]);
        Self {
            entry,
            display: MoneyDisplay::default(),
            prefix: None,
            suffix: None,
        }
    }

    /// 指定静态币种（如 `Currency::from_static("USD")`）；与 `currency_field` 同时设置时作为未知币种的回退币种。
    pub fn currency(mut self, currency: Currency) -> Self {
        self.display.currency = Some(currency);
        self
    }

    /// 动态读取同条记录中的币种代码字段（如 `"currency"`），经 `Currency::custom` 安全解析。
    pub fn currency_field(mut self, field_name: impl Into<String>) -> Self {
        self.display.currency_field = Some(field_name.into());
        self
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

    /// `colored()` 与 `signed()` 的盈亏语义组合别名。
    pub fn pnl(self) -> Self {
        self.signed().colored()
    }

    /// 以 ISO 币种代码替代符号展示（如 `USD 1,234.56`）。
    pub fn with_code(mut self) -> Self {
        self.display.show_code = true;
        self
    }

    /// 改按主单位十进制字符串无损解析（默认按最小货币单位整数解析）。
    pub fn major_units(mut self) -> Self {
        self.display.minor_units = false;
        self
    }

    /// 指定本条目最小货币单位的小数位数，优先于币种位数。超过 [`Currency::MAX_DECIMALS`] 时 panic。
    /// 只影响显示：`MoneyInput` 的 `currency_field` 命中时按币种位数换算，动态币种的账本用
    /// [`Currency::register_decimals`]。
    pub fn scale(mut self, scale: u8) -> Self {
        assert!(scale <= Currency::MAX_DECIMALS, "money scale out of range");
        self.display.scale = Some(scale);
        self
    }

    /// 金额严格为 0 时显示的占位文案（如 `"-"` 或 `"—"`），替代 `$0.00`。
    pub fn zero_placeholder(mut self, placeholder: impl IntoClosure<String>) -> Self {
        self.display.zero_placeholder = Some(placeholder.into_closure());
        self
    }

    pub fn prefix(mut self, prefix: impl IntoClosure<String>) -> Self {
        self.prefix = Some(prefix.into_closure());
        self
    }

    pub fn suffix(mut self, suffix: impl IntoClosure<String>) -> Self {
        self.suffix = Some(suffix.into_closure());
        self
    }

    fn decorate(&self, ctx: &ClosureCtx<'_>, text: &str) -> String {
        let mut out = text.to_owned();
        if let Some(prefix) = &self.prefix {
            out.insert_str(0, &prefix.get(ctx));
        }
        if let Some(suffix) = &self.suffix {
            out.push_str(&suffix.get(ctx));
        }
        out
    }
}

impl InfolistEntry for MoneyEntry {
    fn entry(&self) -> &Entry {
        &self.entry
    }

    fn value(&self, prepared: &PreparedEntry<'_>, sink: &mut RenderSink<'_>) {
        let resolved = prepared.resolved();
        if let Some(amount) = self
            .display
            .value_view(prepared.ctx(), resolved.as_deref(), |text| {
                self.decorate(prepared.ctx(), text)
            })
        {
            sink.render(amount);
        } else {
            prepared.text_or_placeholder(&prepared.state(), sink);
        }
    }
}

entry_builders!(MoneyEntry);
