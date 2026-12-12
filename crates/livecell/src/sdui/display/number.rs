//! NumberFormatter：千分位、小数位与前后缀的服务端数字格式化。不接触浏览器 locale，同一取值在各处显示一致；非有限数写成占位横线。

use super::display_style;
use crate::sdui::i18n::{I18n, Locale};
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, SchemaComponent};
use crate::sdui::{push_style, RenderSink, RenderSsr, RenderSsrExt};

/// 金额的小数位，各组件的 `currency` 共用。
pub(crate) const CURRENCY_PRECISION: u8 = 2;

/// `NumberFormatter`、`NumberEntry` 与 `NumberColumn` 共用的数值格式配置与渲染。
pub(crate) struct NumberFormat {
    precision: Option<u8>,
    group_separator: String,
    decimal_separator: String,
    currency: Option<Closure<String>>,
    viewer_locale: bool,
}

impl Default for NumberFormat {
    fn default() -> Self {
        Self {
            precision: None,
            group_separator: ",".to_string(),
            decimal_separator: ".".to_string(),
            currency: None,
            viewer_locale: false,
        }
    }
}

impl NumberFormat {
    pub(crate) fn set_precision(&mut self, precision: u8) {
        self.precision = Some(precision);
    }

    pub(crate) fn set_group_separator(&mut self, separator: impl Into<String>) {
        self.group_separator = separator.into();
    }

    pub(crate) fn set_decimal_separator(&mut self, separator: impl Into<String>) {
        self.decimal_separator = separator.into();
    }

    pub(crate) fn set_currency(&mut self, symbol: impl IntoClosure<String>) {
        self.precision = Some(CURRENCY_PRECISION);
        self.currency = Some(symbol.into_closure());
    }

    pub(crate) fn enable_viewer_locale(&mut self) {
        self.viewer_locale = true;
    }

    pub(crate) fn format(&self, ctx: &ClosureCtx<'_>, value: f64) -> String {
        let currency = self.currency.as_ref().map(|symbol| symbol.get(ctx));
        if self.viewer_locale {
            return viewer_locale_text(ctx.locale(), value, self.precision, currency.as_deref());
        }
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
    }
}

macro_rules! number_format_builders {
    ($ty:ty) => {
        impl $ty {
            /// 固定小数位并四舍五入。
            pub fn precision(mut self, precision: u8) -> Self {
                self.format.set_precision(precision);
                self
            }

            pub fn group_separator(mut self, separator: impl Into<String>) -> Self {
                self.format.set_group_separator(separator);
                self
            }

            pub fn decimal_separator(mut self, separator: impl Into<String>) -> Self {
                self.format.set_decimal_separator(separator);
                self
            }

            /// 金额：两位小数加货币符号，例如 `¥`、`CNY `，负号在符号前（`-¥345.00`）。
            pub fn currency(mut self, symbol: impl IntoClosure<String>) -> Self {
                self.format.set_currency(symbol);
                self
            }
        }
    };
    ($ty:ty, viewer_locale) => {
        number_format_builders!($ty);
        impl $ty {
            /// 按页面语言格式化，忽略 `group_separator` 与 `decimal_separator`。
            pub fn viewer_locale(mut self) -> Self {
                self.format.enable_viewer_locale();
                self
            }
        }
    };
}
pub(crate) use number_format_builders;

pub struct NumberFormatter {
    value: Closure<f64>,
    format: NumberFormat,
    prefix: Option<Closure<String>>,
    suffix: Option<Closure<String>>,
}

impl NumberFormatter {
    pub fn make(value: impl IntoClosure<f64>) -> Self {
        Self {
            value: value.into_closure(),
            format: NumberFormat::default(),
            prefix: None,
            suffix: None,
        }
    }

    pub fn prefix(mut self, prefix: impl IntoClosure<String>) -> Self {
        self.prefix = Some(prefix.into_closure());
        self
    }

    pub fn suffix(mut self, suffix: impl IntoClosure<String>) -> Self {
        self.suffix = Some(suffix.into_closure());
        self
    }

    pub fn render(&self, sink: &mut RenderSink<'_>) {
        self.render_schema(&ClosureCtx::empty(), sink);
    }

    pub fn render_to_string(&self) -> String {
        RenderSsrExt::render_to_string(self)
    }
}

number_format_builders!(NumberFormatter);

impl RenderSsr for NumberFormatter {
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        self.render_schema(&ClosureCtx::empty(), sink);
    }
}

impl SchemaComponent for NumberFormatter {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let mut text = String::new();
        if let Some(prefix) = &self.prefix {
            text.push_str(&prefix.get(ctx));
        }
        text.push_str(&self.format.format(ctx, self.value.get(ctx)));
        if let Some(suffix) = &self.suffix {
            text.push_str(&suffix.get(ctx));
        }
        sink.buf.push_static("<span class=\"kxed-number\">");
        sink.buf.push_escaped(&text);
        sink.buf.push_static("</span>");
        push_style(sink, display_style());
    }
}

/// 千分位与小数位格式化，独立于组件供表格列与 infolist entry 直接调用。非有限数写成 `-`，不把 `NaN` 或 `inf` 交给最终用户。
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

/// `viewer_locale()` 打开后的数值文本：数字按页面语言分组并写小数点；币种是 ISO 4217 代码时整段按该语言的货币格式输出，小数位取币种的标准位数，不是代码（如 `¥`）时把它按 `currency_text` 拼在本地化数字前。非有限数写成 `-`。
pub(crate) fn viewer_locale_text(
    locale: &Locale,
    value: f64,
    precision: Option<u8>,
    currency: Option<&str>,
) -> String {
    if !value.is_finite() {
        return "-".to_string();
    }
    let number = || I18n::format_number(locale, value, precision);
    match currency {
        Some(currency) => I18n::format_currency(locale, value, currency)
            .unwrap_or_else(|_| currency_text(&number(), currency)),
        None => number(),
    }
}

/// 给 `format_number` 的结果加货币符号：负号在符号前（`-¥345.00`、`-USD 12.50`），与 zh-CN、en-US 的 `Intl.NumberFormat` 和财务报表一致；舍入成零的负数不带负号，非有限数的占位横线原样返回。
pub(crate) fn currency_text(number: &str, symbol: &str) -> String {
    if number == "-" {
        return number.to_string();
    }
    match number.strip_prefix('-') {
        Some(digits) if digits.bytes().any(|byte| (b'1'..=b'9').contains(&byte)) => {
            format!("-{symbol}{digits}")
        }
        Some(digits) => format!("{symbol}{digits}"),
        None => format!("{symbol}{number}"),
    }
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
