//! 数值 entry：详情里的数量与金额。与 `NumberColumn` 同一套格式化，千分位与小数位由 `format_number` 在服务端写成文本，货币符号或代码写在数字前、负号在符号前，列表与详情因此显示同一个字符串。

use super::builders::entry_builders;
use super::chrome::{Entry, PreparedEntry};
use super::InfolistEntry;
use crate::sdui::display::{currency_text, format_number, viewer_locale_text, CURRENCY_PRECISION};
use crate::sdui::schema::{Closure, ElementKind, IntoClosure};
use crate::sdui::Html;
use serde_json::Value;

/// 数值条目。取值是数字或数字字符串时格式化，其余取值退回原文，空值走 placeholder。
pub struct NumberEntry {
    entry: Entry,
    precision: Option<u8>,
    group_separator: String,
    decimal_separator: String,
    prefix: Option<Closure<String>>,
    suffix: Option<Closure<String>>,
    currency: Option<Closure<String>>,
    viewer_locale: bool,
}

impl NumberEntry {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            entry: Entry::new(name, ElementKind::INFOLIST_ENTRY_VALUE),
            precision: None,
            group_separator: ",".to_string(),
            decimal_separator: ".".to_string(),
            prefix: None,
            suffix: None,
            currency: None,
            viewer_locale: false,
        }
    }

    /// 固定小数位并四舍五入。
    pub fn precision(mut self, precision: u8) -> Self {
        self.precision = Some(precision);
        self
    }

    pub fn group_separator(mut self, separator: impl Into<String>) -> Self {
        self.group_separator = separator.into();
        self
    }

    pub fn decimal_separator(mut self, separator: impl Into<String>) -> Self {
        self.decimal_separator = separator.into();
        self
    }

    pub fn prefix(mut self, prefix: impl IntoClosure<String>) -> Self {
        self.prefix = Some(prefix.into_closure());
        self
    }

    /// 计量单位等后缀，例如 ` kg`。
    pub fn suffix(mut self, suffix: impl IntoClosure<String>) -> Self {
        self.suffix = Some(suffix.into_closure());
        self
    }

    /// 金额：与 `NumberColumn::currency` 相同，两位小数加货币符号，例如 `¥` 或 `CNY `，负号在符号前。
    pub fn currency(mut self, symbol: impl IntoClosure<String>) -> Self {
        self.precision = Some(CURRENCY_PRECISION);
        self.currency = Some(symbol.into_closure());
        self
    }

    /// 按页面语言格式化，与 `NumberColumn::viewer_locale` 相同；前缀与后缀照常拼接。
    pub fn viewer_locale(mut self) -> Self {
        self.viewer_locale = true;
        self
    }
}

fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse::<f64>().ok(),
        _ => None,
    }
    .filter(|number| number.is_finite())
}

impl InfolistEntry for NumberEntry {
    fn entry(&self) -> &Entry {
        &self.entry
    }

    fn value(&self, prepared: &PreparedEntry<'_>) -> Html {
        let Some(value) = prepared.resolved().as_deref().and_then(number) else {
            return prepared.text_or_placeholder(&prepared.state());
        };
        let currency = self
            .currency
            .as_ref()
            .map(|symbol| symbol.get(prepared.ctx()));
        let mut text = if self.viewer_locale {
            viewer_locale_text(
                prepared.ctx().locale(),
                value,
                self.precision,
                currency.as_deref(),
            )
        } else {
            let number = format_number(
                value,
                self.precision,
                &self.group_separator,
                &self.decimal_separator,
            );
            match &currency {
                Some(symbol) => currency_text(&number, symbol),
                None => number,
            }
        };
        if let Some(prefix) = &self.prefix {
            text.insert_str(0, &prefix.get(prepared.ctx()));
        }
        if let Some(suffix) = &self.suffix {
            text.push_str(&suffix.get(prepared.ctx()));
        }
        Html::text(&text)
    }
}

entry_builders!(NumberEntry);
