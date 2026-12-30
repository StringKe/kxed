//! `MultiMoneyColumn` 与 `MultiMoneyEntry` 共用的逐币种解析、格式化与渲染。

use super::money::{FALLBACK_DECIMALS, format_unknown_currency, parse_value_minor_i128};
use crate::sdui::schema::{Closure, ClosureCtx};
use crate::sdui::{RenderSink, View, view};
use kxed_utils::money::{Currency, format_summary_i128};
use serde_json::Value;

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
