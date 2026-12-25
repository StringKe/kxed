//! MoneyValue：独立金额文本，格式化与表格金额列、Infolist 金额条目共用 `MoneyDisplay`。

use super::{MoneyDisplay, empty::render_empty};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::table::column_style;
use crate::sdui::{RenderSink, push_style};
use kxed_utils::money::Currency;
use serde_json::Value;

/// 金额文本：默认按最小货币单位整数解析，字符串按精确十进制解析；无法解析时显示空值占位。
pub struct MoneyValue {
    value: Value,
    display: MoneyDisplay,
    suffix: Option<String>,
}

impl MoneyValue {
    /// `value` 是最小货币单位整数或数字字符串，例如 `123456` 在 USD 下显示 `$1,234.56`。
    pub fn make(value: impl Into<Value>) -> Self {
        Self {
            value: value.into(),
            display: MoneyDisplay::default(),
            suffix: None,
        }
    }

    /// `amount` 是已格式化的十进制字符串（如 `"1234.50"`），`code` 是币种代码字符串。
    /// 代码不合法或无法识别时按两位小数输出数字并在后面带上原代码，不报错；小数位超过两位的未知币种显示空值占位。
    pub fn decimal(amount: impl Into<String>, code: &str) -> Self {
        let mut display = MoneyDisplay {
            minor_units: false,
            ..MoneyDisplay::default()
        };
        let mut suffix = None;
        match Currency::custom(code) {
            Ok(currency) => display.currency = Some(currency),
            Err(_) => suffix = Some(code.trim().to_owned()).filter(|c| !c.is_empty()),
        }
        Self {
            value: Value::String(amount.into()),
            display,
            suffix,
        }
    }

    pub fn currency(mut self, currency: Currency) -> Self {
        self.display.currency = Some(currency);
        self
    }

    /// 显式输出正负号。
    pub fn signed(mut self) -> Self {
        self.display.signed = true;
        self
    }

    /// 盈亏语义色：正数绿、负数红、零中性。
    pub fn colored(mut self) -> Self {
        self.display.colored = true;
        self
    }

    pub(super) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        match self
            .display
            .value_view(ctx, Some(&self.value), |text| match &self.suffix {
                Some(code) => format!("{text} {code}"),
                None => text.to_owned(),
            }) {
            Some(amount) => {
                push_style(sink, column_style());
                sink.render(amount);
            }
            None => render_empty(super::empty_text(), sink),
        }
    }
}
