//! 金融级定点数金额输入框：全程整数/字符串定点数校验与转换，零 `f64`，兼容 `@alpinejs/csp`。
//! 固定输出 `inputmode="decimal"` 与 `tabular-nums` 右对齐，支持 `Currency` 前后缀、小数位校验与最小货币单位整数提交。

mod validation;

use crate::sdui::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    validation::Rule,
    Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::sdui::{Html, HtmlDiv, HtmlInput, HtmlSpan, ToHtml};
use kxed_utils::money::{parse_minor_units_i128, Currency, Money};
use std::sync::{
    atomic::{AtomicBool, AtomicU8, Ordering as AtomicOrdering},
    Arc,
};
use validation::{
    dehydrate_minor_units, hydrate_display_value, validate_money_max, validate_money_min,
    validate_money_value,
};

const MONEY_INPUT: ElementKind = ElementKind::new("kxed-money-input");
const MONEY_STYLE: &str = "font-variant-numeric:tabular-nums;text-align:right";

pub struct MoneyInput {
    pub(crate) field: Field,
    value: Closure<String>,
    currency: Option<Currency>,
    scale: Arc<AtomicU8>,
    minor_units: Arc<AtomicBool>,
    min: Option<Closure<String>>,
    max: Option<Closure<String>>,
}

impl MoneyInput {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, ElementKind::TEXT_INPUT);
        let scale = Arc::new(AtomicU8::new(2));
        let minor_units = Arc::new(AtomicBool::new(true));
        let scale_rule = Arc::clone(&scale);
        let minor_rule = Arc::clone(&minor_units);
        field
            .rules
            .push(Rule::custom_with_key("money_decimal", move |value, ctx| {
                validate_money_value(
                    ctx,
                    value,
                    scale_rule.load(AtomicOrdering::Relaxed),
                    minor_rule.load(AtomicOrdering::Relaxed),
                )
            }));
        let dehydrate_scale = Arc::clone(&scale);
        let dehydrate_minor = Arc::clone(&minor_units);
        field.dehydrate.state_using = Some(Closure::new(move |ctx| {
            if dehydrate_minor.load(AtomicOrdering::Relaxed) {
                dehydrate_minor_units(ctx, dehydrate_scale.load(AtomicOrdering::Relaxed))
            } else {
                ctx.get(ctx.name())
                    .cloned()
                    .unwrap_or(serde_json::Value::Null)
            }
        }));
        Self {
            field,
            value: Closure::value(String::new()),
            currency: None,
            scale,
            minor_units,
            min: None,
            max: None,
        }
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = value.into_closure();
        self
    }

    /// 以 `Money` 初始化主单位回显值，并自动同步对应币种与小数位。
    pub fn initial_money(self, money: Money) -> Self {
        self.currency(money.currency())
            .value(money.format_plain_ungrouped())
    }

    /// 绑定 `Currency`：自动同步 `scale = currency.decimals()`，并按币种习惯放到前缀或后缀（如 `USDT` 放后缀）。
    pub fn currency(mut self, currency: Currency) -> Self {
        self.scale
            .store(currency.decimals(), AtomicOrdering::Relaxed);
        self.currency = Some(currency);
        self
    }

    /// 允许的最大小数位数，默认 `2`。设为 `0` 时只接受整数金额。
    pub fn scale(self, scale: u8) -> Self {
        self.scale.store(scale, AtomicOrdering::Relaxed);
        self
    }

    /// 改按主单位十进制字符串存储与提交（默认按最小货币单位整数 `i64` 双向转换）。
    pub fn major_units(self) -> Self {
        self.minor_units.store(false, AtomicOrdering::Relaxed);
        self
    }

    /// 最小值校验（字符串定点数，如 `"0.00"`、`"-100.50"`）。
    pub fn min(mut self, value: impl IntoClosure<String>) -> Self {
        let min = value.into_closure();
        let bound = min.clone();
        let scale = Arc::clone(&self.scale);
        let minor_units = Arc::clone(&self.minor_units);
        self.field
            .rules
            .push(Rule::custom_with_key("money_min", move |value, ctx| {
                let floor = bound.get(ctx);
                validate_money_min(
                    ctx,
                    value,
                    &floor,
                    scale.load(AtomicOrdering::Relaxed),
                    minor_units.load(AtomicOrdering::Relaxed),
                )
            }));
        self.min = Some(min);
        self
    }

    /// 最大值校验（字符串定点数，如 `"999999.99"`）。
    pub fn max(mut self, value: impl IntoClosure<String>) -> Self {
        let max = value.into_closure();
        let bound = max.clone();
        let scale = Arc::clone(&self.scale);
        let minor_units = Arc::clone(&self.minor_units);
        self.field
            .rules
            .push(Rule::custom_with_key("money_max", move |value, ctx| {
                let ceiling = bound.get(ctx);
                validate_money_max(
                    ctx,
                    value,
                    &ceiling,
                    scale.load(AtomicOrdering::Relaxed),
                    minor_units.load(AtomicOrdering::Relaxed),
                )
            }));
        self.max = Some(max);
        self
    }

    /// 将定点数金额字符串无损换算为最小货币单位整数（如 `scale = 2` 时 `"12.34"` -> `Some(1234)`）。
    pub fn parse_minor_units(text: &str, scale: u8) -> Option<i128> {
        parse_minor_units_i128(text, scale).ok()
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let (prepared, raw_value) = self.field.bind(&self.value, ctx);
        let ctx = prepared.ctx();
        let scale = self.scale.load(AtomicOrdering::Relaxed);
        let minor_units = self.minor_units.load(AtomicOrdering::Relaxed);
        let display =
            hydrate_display_value(&raw_value, ctx.get(&prepared.name), scale, minor_units);
        let min = self
            .min
            .as_ref()
            .map(|bound| bound.get(&ctx))
            .filter(|text| !text.is_empty());
        let max = self
            .max
            .as_ref()
            .map(|bound| bound.get(&ctx))
            .filter(|text| !text.is_empty());
        let currency_symbol = self
            .currency
            .as_ref()
            .map(|ccy| ccy.symbol().trim())
            .filter(|text| !text.is_empty());
        let currency_as_suffix = self
            .currency
            .as_ref()
            .is_some_and(Currency::is_symbol_suffix);

        let mut input = HtmlInput::new()
            .with_attributes(prepared.control_attributes())
            .class(MONEY_INPUT.default_classes())
            .id(&prepared.name)
            .r#type("text")
            .inputmode("decimal")
            .autocomplete("off")
            .name(&prepared.name)
            .value(&display)
            .attr("style", MONEY_STYLE)
            .data("kxed-money", "")
            .data("kxed-money-scale", scale.to_string())
            .data("kxed-tabular-nums", "true");
        if minor_units {
            input = input.data("kxed-money-minor-units", "true");
        }
        if let Some(min) = &min {
            input = input.data("min", min);
        }
        if let Some(max) = &max {
            input = input.data("max", max);
        }

        let mut wrap = HtmlDiv::new().class(ElementKind::INPUT_WRAP.default_classes());
        if let Some(prefix) = &prepared.field().prefix {
            wrap = wrap.child(affix(prefix.get(&ctx), false));
        } else if !currency_as_suffix {
            if let Some(symbol) = currency_symbol {
                wrap = wrap.child(affix(Html::text(symbol), true));
            }
        }
        wrap = wrap.child(input);
        if let Some(suffix) = &prepared.field().suffix {
            wrap = wrap.child(affix(suffix.get(&ctx), false));
        } else if currency_as_suffix {
            if let Some(symbol) = currency_symbol {
                wrap = wrap.child(affix(Html::text(symbol), true));
            }
        }
        prepared.wrap(wrap.to_html(), FieldChrome::Group, None)
    }
}

fn affix(content: Html, currency: bool) -> Html {
    let mut span = HtmlSpan::new()
        .class(ElementKind::AFFIX.default_classes())
        .child(content);
    if currency {
        span = span.data("kxed-money-currency", "");
    }
    span.to_html()
}

field_builders!(MoneyInput);
