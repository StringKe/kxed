//! `MoneyColumn` 与 `MoneyEntry` 共用的零 `f64` 金额解析、动态币种降级与盈亏语义色渲染。

use crate::sdui::schema::ClosureCtx;
use crate::sdui::value::cell_text;
use crate::sdui::{Html, HtmlSpan, ToHtml};
use kxed_utils::money::{
    format_minor_grouped_i128, format_summary_i128, parse_minor_units_i128, Currency, Money,
};
use serde_json::Value;

const FALLBACK_DECIMALS: u8 = 2;

/// 金额展示配置（支持静态币种、动态行内币种字段、显式正负号与盈亏语义色）。
#[derive(Clone, Debug)]
pub(crate) struct MoneyDisplay {
    pub currency: Option<Currency>,
    pub currency_field: Option<String>,
    pub signed: bool,
    pub colored: bool,
    pub show_code: bool,
    pub minor_units: bool,
}

impl Default for MoneyDisplay {
    fn default() -> Self {
        Self {
            currency: None,
            currency_field: None,
            signed: false,
            colored: false,
            show_code: false,
            minor_units: true,
        }
    }
}

impl MoneyDisplay {
    /// 解析行内币种：优先读取 `currency_field`（支持全量 ISO 4217、稳定币及 2–8 位合法自定义代码，拒绝非法与 XSS 字符），失败时降级到静态币种。
    pub(crate) fn resolve_currency(&self, ctx: &ClosureCtx<'_>) -> Option<Currency> {
        if let Some(field) = &self.currency_field {
            let raw = cell_text(ctx.get(field));
            if let Ok(currency) = Currency::custom(&raw) {
                return Some(currency);
            }
        }
        self.currency
    }

    /// 渲染金额节点：严格零 `f64`，合法 ISO/自定义币种保留标识，非法/XSS 字符不拼 raw 字符，所有文本经 `Html::text` 自动转义。
    pub(crate) fn render_value(
        &self,
        ctx: &ClosureCtx<'_>,
        raw: Option<&Value>,
        decorate_text: impl FnOnce(&str) -> String,
    ) -> Option<Html> {
        let value = raw?;
        let currency = self.resolve_currency(ctx);
        let decimals = currency.map_or(FALLBACK_DECIMALS, |ccy| ccy.decimals());
        let minor = parse_value_minor_i128(value, decimals, self.minor_units)?;

        let formatted = match currency {
            Some(ccy) => format_summary_i128(minor, ccy, self.show_code, self.signed),
            None => format_unknown_currency(minor, decimals, self.signed),
        };
        let display_text = decorate_text(&formatted);
        Some(render_money_span(
            minor,
            &display_text,
            self.colored,
            currency.is_none(),
        ))
    }

    /// 汇总行格式化：动态币种表必须汇总行本身携带单一合法币种（拒绝 `MIXED` 与非法币种），否则拒绝混算并降级返回空串。
    pub(crate) fn format_summary(&self, ctx: &ClosureCtx<'_>, field_name: &str) -> String {
        let currency = if let Some(field) = &self.currency_field {
            let raw_ccy = cell_text(ctx.get(field));
            if raw_ccy.trim().eq_ignore_ascii_case("MIXED") {
                return String::new();
            }
            match Currency::custom(&raw_ccy) {
                Ok(ccy) => ccy,
                Err(_) => return String::new(),
            }
        } else if let Some(ccy) = self.currency {
            ccy
        } else {
            return String::new();
        };

        let Some(raw) = ctx.get(field_name) else {
            return String::new();
        };
        let Some(minor) = parse_value_minor_i128(raw, currency.decimals(), self.minor_units) else {
            return String::new();
        };
        format_summary_i128(minor, currency, self.show_code, self.signed)
    }
}

/// 零 `f64` 提取最小货币单位整数：只接受 JSON 整数或精确十进制字符串。
pub(crate) fn parse_value_minor_i128(
    value: &Value,
    decimals: u8,
    minor_units: bool,
) -> Option<i128> {
    match value {
        Value::Number(num) => {
            if let Some(v) = num.as_i64() {
                return if minor_units {
                    Some(i128::from(v))
                } else {
                    i128::from(v).checked_mul(10i128.pow(u32::from(decimals)))
                };
            }
            if let Some(v) = num.as_u64() {
                return if minor_units {
                    Some(i128::from(v))
                } else {
                    i128::from(v).checked_mul(10i128.pow(u32::from(decimals)))
                };
            }
            None
        }
        Value::String(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return None;
            }
            if minor_units {
                parse_minor_units_i128(trimmed, 0).ok()
            } else {
                parse_minor_units_i128(trimmed, decimals).ok()
            }
        }
        _ => None,
    }
}

/// 未知币种降级：仅输出精确纯数字与正负号，绝不拼接原始未知币种字符串以防 XSS。
fn format_unknown_currency(minor: i128, decimals: u8, signed: bool) -> String {
    let body = format_minor_grouped_i128(minor, decimals);
    if signed && minor > 0 {
        format!("+{body}")
    } else {
        body
    }
}

fn render_money_span(minor: i128, text: &str, colored: bool, unknown_currency: bool) -> Html {
    let (sign_state, semantic_class) = if minor > 0 {
        ("positive", "kxed-money-positive")
    } else if minor < 0 {
        ("negative", "kxed-money-negative")
    } else {
        ("zero", "kxed-money-zero")
    };
    let mut class_name = String::from("kxed-money-value");
    if colored {
        class_name.push(' ');
        class_name.push_str(semantic_class);
    }
    let mut span = HtmlSpan::new()
        .class(&class_name)
        .attr("style", "font-variant-numeric:tabular-nums")
        .data("kxed-money-sign", sign_state)
        .child(Html::text(text));
    if unknown_currency {
        span = span.data("kxed-money-unknown-currency", "true");
    }
    span.to_html()
}

/// 由已知 `Money` 直接格式化并套用可选符号/代码策略（供测试与辅助调用）。
#[allow(dead_code)]
pub(crate) fn format_money(money: Money, show_code: bool, signed: bool) -> String {
    match (show_code, signed) {
        (true, true) => money.format_signed_with_code(),
        (true, false) => money.format_with_code(),
        (false, true) => money.format_signed(),
        (false, false) => money.format_with_symbol(),
    }
}
