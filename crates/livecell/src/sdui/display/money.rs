//! `MoneyColumn` 与 `MoneyEntry` 共用的零 `f64` 金额解析、动态币种降级与盈亏语义色渲染。

use crate::sdui::schema::{Closure, ClosureCtx};
use crate::sdui::value::cell_text;
use crate::sdui::{RenderSink, View, view};
use kxed_utils::money::{
    Currency, format_minor_grouped_i128, format_summary_i128, parse_minor_units_i128,
};
use serde_json::Value;

const FALLBACK_DECIMALS: u8 = 2;

/// 金额展示配置（支持静态币种、动态行内币种字段、显式正负号、盈亏语义色与零值占位）。
#[derive(Clone)]
pub(crate) struct MoneyDisplay {
    pub currency: Option<Currency>,
    pub currency_field: Option<String>,
    pub signed: bool,
    pub colored: bool,
    pub show_code: bool,
    pub minor_units: bool,
    pub zero_placeholder: Option<Closure<String>>,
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
            zero_placeholder: None,
        }
    }
}

impl MoneyDisplay {
    /// 解析行内币种：优先读取 `currency_field`（支持全量 ISO 4217、稳定币及 2 到 8 位合法自定义代码，拒绝非法与 XSS 字符），失败时降级到静态币种。
    pub(crate) fn resolve_currency(&self, ctx: &ClosureCtx<'_>) -> Option<Currency> {
        if let Some(field) = &self.currency_field {
            let raw = cell_text(ctx.get(field));
            if let Ok(currency) = Currency::custom(&raw) {
                return Some(currency);
            }
        }
        self.currency
    }

    /// 渲染金额节点：严格零 `f64`，合法 ISO/自定义币种保留标识，非法/XSS 字符不拼 raw 字符，所有文本经 `HtmlBuffer::push_escaped` 自动转义。
    pub(crate) fn value_view(
        &self,
        ctx: &ClosureCtx<'_>,
        raw: Option<&Value>,
        decorate_text: impl FnOnce(&str) -> String,
    ) -> Option<impl View> {
        let value = raw?;
        let currency = self.resolve_currency(ctx);
        let decimals = currency.map_or(FALLBACK_DECIMALS, |ccy| ccy.decimals());
        let minor = parse_value_minor_i128(value, decimals, self.minor_units)?;

        if minor == 0
            && let Some(placeholder) = &self.zero_placeholder
        {
            return Some(money_span(0, placeholder.get(ctx), true, false, true));
        }

        let formatted = match currency {
            Some(ccy) => format_summary_i128(minor, ccy, self.show_code, self.signed),
            None => format_unknown_currency(minor, decimals, self.signed),
        };
        let display_text = decorate_text(&formatted);
        Some(money_span(
            minor,
            display_text,
            self.colored,
            currency.is_none(),
            false,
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
        if minor == 0
            && let Some(placeholder) = &self.zero_placeholder
        {
            return placeholder.get(ctx);
        }
        format_summary_i128(minor, currency, self.show_code, self.signed)
    }
}

/// 多币种金额映射展示配置（如 `{"INR": 12000, "USD": 500}`）：按币种分别格式化展示，绝不跨币种相加。
#[derive(Clone)]
pub(crate) struct MultiMoneyDisplay {
    pub signed: bool,
    pub colored: bool,
    pub show_code: bool,
    pub minor_units: bool,
    pub hide_zero: bool,
    pub stacked: bool,
    pub zero_placeholder: Option<Closure<String>>,
}

impl Default for MultiMoneyDisplay {
    fn default() -> Self {
        Self {
            signed: false,
            colored: false,
            show_code: false,
            minor_units: true,
            hide_zero: false,
            stacked: false,
            zero_placeholder: None,
        }
    }
}

pub(crate) struct MultiMoneyItem {
    pub code: Option<String>,
    pub minor: i128,
    pub text: String,
    pub unknown_currency: bool,
    pub is_zero_placeholder: bool,
}

impl MultiMoneyDisplay {
    /// 将币种映射解析为有序的逐币种展示项，严格按币种独立解析与格式化，绝不做跨币种汇总。
    pub(crate) fn resolve_items(
        &self,
        ctx: &ClosureCtx<'_>,
        raw: Option<&Value>,
    ) -> Vec<MultiMoneyItem> {
        let Some(Value::Object(map)) = raw else {
            return Vec::new();
        };
        let mut entries: Vec<(&String, &Value)> = map.iter().collect();
        entries.sort_by_key(|(a, _)| *a);

        let mut items = Vec::with_capacity(entries.len());
        for (raw_code, amount_val) in entries {
            let currency = Currency::custom(raw_code).ok();
            let decimals = currency.map_or(FALLBACK_DECIMALS, |ccy| ccy.decimals());
            let Some(minor) = parse_value_minor_i128(amount_val, decimals, self.minor_units) else {
                continue;
            };
            if minor == 0 && self.hide_zero {
                continue;
            }
            if minor == 0
                && let Some(placeholder) = &self.zero_placeholder
            {
                items.push(MultiMoneyItem {
                    code: currency.map(|c| c.code().to_string()),
                    minor: 0,
                    text: placeholder.get(ctx),
                    unknown_currency: currency.is_none(),
                    is_zero_placeholder: true,
                });
                continue;
            }
            let text = match currency {
                Some(ccy) => format_summary_i128(minor, ccy, self.show_code, self.signed),
                None => format_unknown_currency(minor, decimals, self.signed),
            };
            items.push(MultiMoneyItem {
                code: currency.map(|c| c.code().to_string()),
                minor,
                text,
                unknown_currency: currency.is_none(),
                is_zero_placeholder: false,
            });
        }
        items
    }

    pub(crate) fn render_items(
        &self,
        items: &[MultiMoneyItem],
        infolist: bool,
        sink: &mut RenderSink<'_>,
    ) {
        let stacked = self.stacked.then_some("true");
        let infolist_attr = infolist.then_some("true");
        let colored = self.colored;
        sink.render(view! {
            <span
                class="kxed-multi-money"
                data-stacked={stacked}
                data-infolist={infolist_attr}
            >
                @for (idx, item) in items.iter().enumerate() key=idx {
                    {render_multi_item(item, colored)}
                }
            </span>
        });
    }

    /// 多币种汇总格式化：按币种分别格式化并用 `" / "` 连接，绝不跨币种相加。
    pub(crate) fn format_summary(&self, ctx: &ClosureCtx<'_>, field_name: &str) -> String {
        let items = self.resolve_items(ctx, ctx.get(field_name));
        if items.is_empty() {
            return String::new();
        }
        items
            .into_iter()
            .map(|item| item.text)
            .collect::<Vec<_>>()
            .join(" / ")
    }
}

fn render_multi_item(item: &MultiMoneyItem, colored: bool) -> impl View {
    let (sign_state, semantic_class) = if item.is_zero_placeholder {
        ("zero", "kxed-money-zero")
    } else if item.minor > 0 {
        ("positive", "kxed-money-positive")
    } else if item.minor < 0 {
        ("negative", "kxed-money-negative")
    } else {
        ("zero", "kxed-money-zero")
    };
    let class = if item.is_zero_placeholder || colored {
        format!("kxed-money-value {semantic_class}")
    } else {
        "kxed-money-value".to_string()
    };
    let code = item.code.as_deref();
    let unknown = item.unknown_currency.then_some("true");
    let zero_placeholder = item.is_zero_placeholder.then_some("true");
    let text = item.text.as_str();
    view! {
        <span
            class={&class}
            data-kxed-currency={code}
            data-kxed-money-sign={sign_state}
            data-kxed-money-zero-placeholder={zero_placeholder}
            data-kxed-money-unknown-currency={unknown}
        >
            {text}
        </span>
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

/// 未知币种降级：仅输出精确纯数字与正负号，不拼接原始未知币种字符串以防 XSS。
fn format_unknown_currency(minor: i128, decimals: u8, signed: bool) -> String {
    let body = format_minor_grouped_i128(minor, decimals);
    if signed && minor > 0 {
        format!("+{body}")
    } else {
        body
    }
}

fn money_span(
    minor: i128,
    text: String,
    colored: bool,
    unknown_currency: bool,
    zero_placeholder: bool,
) -> impl View {
    let (sign_state, semantic_class) = if zero_placeholder {
        ("zero", "kxed-money-zero")
    } else if minor > 0 {
        ("positive", "kxed-money-positive")
    } else if minor < 0 {
        ("negative", "kxed-money-negative")
    } else {
        ("zero", "kxed-money-zero")
    };
    let class = if zero_placeholder || colored {
        format!("kxed-money-value {semantic_class}")
    } else {
        "kxed-money-value".to_string()
    };
    let unknown = unknown_currency.then_some("true");
    let zero_attr = zero_placeholder.then_some("true");
    view! {
        <span
            class={&class}
            data-kxed-money-sign={sign_state}
            data-kxed-money-zero-placeholder={zero_attr}
            data-kxed-money-unknown-currency={unknown}
        >
            {text}
        </span>
    }
}
