//! 定点数金额输入框：全程整数/字符串定点数校验与转换，零 `f64`，兼容 `@alpinejs/csp`。
//! 固定输出 `inputmode="decimal"` 与 `tabular-nums`（左对齐，同 NumberInput），支持 `Currency` 前后缀、小数位校验与最小货币单位整数提交。

mod validation;

use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, IntoClosure,
    field::{Field, FieldChrome},
    field_api::field_builders,
    validation::Rule,
};
use crate::sdui::value::cell_text;
use crate::sdui::{AttrBagExt, Lazy, PreEscaped, RenderSink, view};
use kxed_utils::money::{Currency, Money, parse_minor_units_i128};
use std::sync::{Arc, RwLock};
use validation::{
    dehydrate_minor_units, hydrate_display_value, validate_money_max, validate_money_min,
    validate_money_value,
};

const MONEY_INPUT: ElementKind = ElementKind::new("kxed-money-input");
const MONEY_STYLE: &str = "font-variant-numeric:tabular-nums";

#[derive(Clone, Debug)]
struct MoneyConfig {
    currency: Option<Currency>,
    currency_field: Option<String>,
    scale: u8,
    minor_units: bool,
}

impl Default for MoneyConfig {
    fn default() -> Self {
        Self {
            currency: None,
            currency_field: None,
            scale: 2,
            minor_units: true,
        }
    }
}

impl MoneyConfig {
    fn resolve_currency(&self, ctx: &ClosureCtx<'_>) -> Option<Currency> {
        if let Some(field) = &self.currency_field {
            let raw = cell_text(ctx.get(field));
            if let Ok(currency) = Currency::custom(&raw) {
                return Some(currency);
            }
        }
        self.currency
    }

    fn resolve_scale(&self, ctx: &ClosureCtx<'_>) -> u8 {
        if let Some(field) = &self.currency_field {
            let raw = cell_text(ctx.get(field));
            if let Ok(currency) = Currency::custom(&raw) {
                return currency.decimals();
            }
        }
        self.scale
    }
}

pub struct MoneyInput {
    pub(crate) field: Field,
    value: Closure<String>,
    config: Arc<RwLock<MoneyConfig>>,
    min: Option<Closure<String>>,
    max: Option<Closure<String>>,
}

impl MoneyInput {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, ElementKind::TEXT_INPUT);
        let config = Arc::new(RwLock::new(MoneyConfig::default()));
        let rule_config = Arc::clone(&config);
        field
            .rules
            .push(Rule::custom_with_key("money_decimal", move |value, ctx| {
                let (scale, minor_units) = {
                    let cfg = rule_config.read().expect("money input config lock");
                    (cfg.resolve_scale(ctx), cfg.minor_units)
                };
                validate_money_value(ctx, value, scale, minor_units)
            }));
        let dehydrate_config = Arc::clone(&config);
        field.dehydrate.state_using = Some(Closure::new(move |ctx| {
            let (scale, minor_units) = {
                let cfg = dehydrate_config.read().expect("money input config lock");
                (cfg.resolve_scale(ctx), cfg.minor_units)
            };
            if minor_units {
                dehydrate_minor_units(ctx, scale)
            } else {
                ctx.get(ctx.name())
                    .cloned()
                    .unwrap_or(serde_json::Value::Null)
            }
        }));
        Self {
            field,
            value: Closure::value(String::new()),
            config,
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

    /// 绑定静态 `Currency`：`scale` 设为 `currency.decimals()`，币种符号按币种习惯放到前缀或后缀（如 `USDT` 放后缀）。
    /// 同时设置 `currency_field` 时，动态字段未命中或非法就回退到这个币种。
    pub fn currency(self, currency: Currency) -> Self {
        let mut cfg = self.config.write().expect("money input config lock");
        cfg.scale = currency.decimals();
        cfg.currency = Some(currency);
        drop(cfg);
        self
    }

    /// 动态读取当前记录或表单状态中的币种代码字段（如 `"currency"`），经 `Currency::custom` 安全解析并同步前后缀与小数位 `scale`；未命中或非法值时回退静态币种或默认 2 位小数无前缀。
    pub fn currency_field(self, field_name: impl Into<String>) -> Self {
        self.config
            .write()
            .expect("money input config lock")
            .currency_field = Some(field_name.into());
        self
    }

    /// 允许的最大小数位数，默认 `2`。设为 `0` 时只接受整数金额。
    pub fn scale(self, scale: u8) -> Self {
        self.config.write().expect("money input config lock").scale = scale;
        self
    }

    /// 改按主单位十进制字符串存储与提交（默认按最小货币单位整数 `i64` 双向转换）。
    pub fn major_units(self) -> Self {
        self.config
            .write()
            .expect("money input config lock")
            .minor_units = false;
        self
    }

    /// 最小值校验（字符串定点数，如 `"0.00"`、`"-100.50"`）。
    pub fn min(mut self, value: impl IntoClosure<String>) -> Self {
        let min = value.into_closure();
        let bound = min.clone();
        let config = Arc::clone(&self.config);
        self.field
            .rules
            .push(Rule::custom_with_key("money_min", move |value, ctx| {
                let floor = bound.get(ctx);
                let (scale, minor_units) = {
                    let cfg = config.read().expect("money input config lock");
                    (cfg.resolve_scale(ctx), cfg.minor_units)
                };
                validate_money_min(ctx, value, &floor, scale, minor_units)
            }));
        self.min = Some(min);
        self
    }

    /// 最大值校验（字符串定点数，如 `"999999.99"`）。
    pub fn max(mut self, value: impl IntoClosure<String>) -> Self {
        let max = value.into_closure();
        let bound = max.clone();
        let config = Arc::clone(&self.config);
        self.field
            .rules
            .push(Rule::custom_with_key("money_max", move |value, ctx| {
                let ceiling = bound.get(ctx);
                let (scale, minor_units) = {
                    let cfg = config.read().expect("money input config lock");
                    (cfg.resolve_scale(ctx), cfg.minor_units)
                };
                validate_money_max(ctx, value, &ceiling, scale, minor_units)
            }));
        self.max = Some(max);
        self
    }

    /// 将定点数金额字符串无损换算为最小货币单位整数（如 `scale = 2` 时 `"12.34"` -> `Some(1234)`）。
    pub fn parse_minor_units(text: &str, scale: u8) -> Option<i128> {
        parse_minor_units_i128(text, scale).ok()
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let (prepared, raw_value) = self.field.bind(&self.value, ctx);
        let ctx = prepared.ctx();
        let (currency, scale, minor_units) = {
            let cfg = self.config.read().expect("money input config lock");
            (
                cfg.resolve_currency(&ctx),
                cfg.resolve_scale(&ctx),
                cfg.minor_units,
            )
        };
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
        let currency_symbol = currency
            .as_ref()
            .map(|ccy| ccy.symbol().trim().to_owned())
            .filter(|text| !text.is_empty());
        let currency_as_suffix = currency.as_ref().is_some_and(Currency::is_symbol_suffix);

        let mut input_attrs = prepared
            .control_attributes()
            .class(MONEY_INPUT.default_classes())
            .id(&prepared.name)
            .attr("type", "text")
            .attr("inputmode", "decimal")
            .attr("autocomplete", "off")
            .name(&prepared.name)
            .attr("value", &display)
            .base_style(MONEY_STYLE)
            .data("kxed-money", "")
            .data("kxed-money-scale", scale.to_string())
            .data("kxed-tabular-nums", "true");
        if minor_units {
            input_attrs = input_attrs.data("kxed-money-minor-units", "true");
        }
        if let Some(min) = &min {
            input_attrs = input_attrs.data("min", min);
        }
        if let Some(max) = &max {
            input_attrs = input_attrs.data("max", max);
        }

        let prefix_raw = prepared.field().prefix.as_ref().map(|p| p.get(&ctx));
        let suffix_raw = prepared.field().suffix.as_ref().map(|s| s.get(&ctx));
        let prefix_ref = prefix_raw.as_deref();
        let suffix_ref = suffix_raw.as_deref();
        let currency_symbol_ref = currency_symbol.as_deref();
        let wrap_class = ElementKind::INPUT_WRAP.default_classes();

        prepared.wrap(
            view! {
                <div class=wrap_class>
                    @match prefix_ref {
                        Some(prefix) => { {Lazy::new(|s: &mut RenderSink<'_>| render_affix_raw(prefix, false, s))} },
                        None => {
                            @if !currency_as_suffix {
                                @match currency_symbol_ref {
                                    Some(symbol) => { {Lazy::new(|s: &mut RenderSink<'_>| render_affix_text(symbol, true, s))} },
                                    None => {},
                                }
                            }
                        },
                    }
                    <input ..input_attrs>
                    @match suffix_ref {
                        Some(suffix) => { {Lazy::new(|s: &mut RenderSink<'_>| render_affix_raw(suffix, false, s))} },
                        None => {
                            @if currency_as_suffix {
                                @match currency_symbol_ref {
                                    Some(symbol) => { {Lazy::new(|s: &mut RenderSink<'_>| render_affix_text(symbol, true, s))} },
                                    None => {},
                                }
                            }
                        },
                    }
                </div>
            },
            FieldChrome::Group,
            None,
            sink,
        );
    }
}

fn render_affix_raw(content: &str, currency: bool, sink: &mut RenderSink<'_>) {
    let class = ElementKind::AFFIX.default_classes();
    let currency_attr = currency.then_some("");
    sink.render(view! {
        <span class=class data-kxed-money-currency=currency_attr>
            {PreEscaped(content)}
        </span>
    });
}

fn render_affix_text(content: &str, currency: bool, sink: &mut RenderSink<'_>) {
    let class = ElementKind::AFFIX.default_classes();
    let currency_attr = currency.then_some("");
    sink.render(view! {
        <span class=class data-kxed-money-currency=currency_attr>
            {content}
        </span>
    });
}

field_builders!(MoneyInput);
