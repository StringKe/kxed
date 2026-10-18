//! NumberFormatter：千分位、小数位与前后缀的服务端数字格式化，对标 Mantine NumberFormatter。
//! 不接触浏览器 locale，同一取值在各处显示一致；非有限数写成占位横线。

use super::display_style;
use crate::schema::{Closure, ClosureCtx, IntoClosure, SchemaComponent};
use crate::{Html, HtmlSpan, ToHtml};

/// 金额的小数位，`NumberColumn::currency` 与 `NumberEntry::currency` 共用。
pub(crate) const CURRENCY_PRECISION: u8 = 2;

pub struct NumberFormatter {
    value: Closure<f64>,
    precision: Option<u8>,
    group_separator: String,
    decimal_separator: String,
    prefix: Option<Closure<String>>,
    suffix: Option<Closure<String>>,
}

impl NumberFormatter {
    pub fn make(value: impl IntoClosure<f64>) -> Self {
        Self {
            value: value.into_closure(),
            precision: None,
            group_separator: ",".to_string(),
            decimal_separator: ".".to_string(),
            prefix: None,
            suffix: None,
        }
    }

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

    pub fn suffix(mut self, suffix: impl IntoClosure<String>) -> Self {
        self.suffix = Some(suffix.into_closure());
        self
    }

    pub fn render(&self) -> Html {
        self.render_schema(&ClosureCtx::empty())
    }
}

impl SchemaComponent for NumberFormatter {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        let mut text = String::new();
        if let Some(prefix) = &self.prefix {
            text.push_str(&prefix.get(context));
        }
        text.push_str(&format_number(
            self.value.get(context),
            self.precision,
            &self.group_separator,
            &self.decimal_separator,
        ));
        if let Some(suffix) = &self.suffix {
            text.push_str(&suffix.get(context));
        }
        HtmlSpan::new()
            .class("kxed-number")
            .child(Html::text(&text))
            .to_html()
            .style(display_style())
    }
}

/// 千分位与小数位格式化，独立于组件供表格列与 infolist entry 直接调用。非有限数写成 `-`，
/// 不把 `NaN` 或 `inf` 交给最终用户。
pub fn format_number(
    value: f64,
    precision: Option<u8>,
    group_separator: &str,
    decimal_separator: &str,
) -> String {
    if !value.is_finite() {
        return "-".to_string();
    }
    let raw = match precision {
        Some(precision) => format!("{:.*}", usize::from(precision), value),
        None => value.to_string(),
    };
    let (sign, digits) = match raw.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", raw.as_str()),
    };
    let (integer, fraction) = match digits.split_once('.') {
        Some((integer, fraction)) => (integer, Some(fraction)),
        None => (digits, None),
    };
    let mut text = format!("{sign}{}", group(integer, group_separator));
    if let Some(fraction) = fraction {
        text.push_str(decimal_separator);
        text.push_str(fraction);
    }
    text
}

fn group(integer: &str, separator: &str) -> String {
    if separator.is_empty() {
        return integer.to_string();
    }
    let digits: Vec<char> = integer.chars().collect();
    let mut grouped = String::with_capacity(integer.len() + integer.len() / 3);
    for (index, digit) in digits.iter().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push_str(separator);
        }
        grouped.push(*digit);
    }
    grouped
}
