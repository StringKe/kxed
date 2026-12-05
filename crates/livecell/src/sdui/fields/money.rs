//! 金融级定点数金额输入框：全程字符串定点数校验与比对，避开浮点精度损失。
//! 固定输出 `inputmode="decimal"` 与 `tabular-nums` 右对齐样式，支持币种前缀、`scale` 小数位与最小/最大值校验。

use crate::sdui::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    validation::Rule,
    Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::sdui::{Html, HtmlDiv, HtmlInput, HtmlSpan, ToHtml};
use serde_json::Value;
use std::cmp::Ordering;
use std::sync::{
    atomic::{AtomicU8, Ordering as AtomicOrdering},
    Arc,
};

const MONEY_INPUT: ElementKind = ElementKind::new("kxed-money-input");
const MONEY_STYLE: &str = "font-variant-numeric:tabular-nums;text-align:right";

pub struct MoneyInput {
    pub(super) field: Field,
    value: Closure<String>,
    currency: Option<Closure<String>>,
    scale: Arc<AtomicU8>,
    min: Option<Closure<String>>,
    max: Option<Closure<String>>,
}

impl MoneyInput {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, ElementKind::TEXT_INPUT);
        let scale = Arc::new(AtomicU8::new(2));
        let scale_rule = Arc::clone(&scale);
        field
            .rules
            .push(Rule::custom_with_key("money_decimal", move |value, ctx| {
                validate_money_value(ctx, value, scale_rule.load(AtomicOrdering::Relaxed))
            }));
        Self {
            field,
            value: Closure::value(String::new()),
            currency: None,
            scale,
            min: None,
            max: None,
        }
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = value.into_closure();
        self
    }

    /// 币种符号或货币代码前缀（如 `¥`、`$`、`USD`）。
    pub fn currency(mut self, symbol: impl IntoClosure<String>) -> Self {
        self.currency = Some(symbol.into_closure());
        self
    }

    /// 允许的最大小数位数，默认 `2`。设为 `0` 时只接受整数金额。
    pub fn scale(self, scale: u8) -> Self {
        self.scale.store(scale, AtomicOrdering::Relaxed);
        self
    }

    /// 最小值校验（字符串定点数，如 `"0.00"`、`"-100.50"`）。
    pub fn min(mut self, value: impl IntoClosure<String>) -> Self {
        let min = value.into_closure();
        let bound = min.clone();
        self.field
            .rules
            .push(Rule::custom_with_key("money_min", move |value, ctx| {
                let floor = bound.get(ctx);
                validate_money_min(ctx, value, &floor)
            }));
        self.min = Some(min);
        self
    }

    /// 最大值校验（字符串定点数，如 `"999999.99"`）。
    pub fn max(mut self, value: impl IntoClosure<String>) -> Self {
        let max = value.into_closure();
        let bound = max.clone();
        self.field
            .rules
            .push(Rule::custom_with_key("money_max", move |value, ctx| {
                let ceiling = bound.get(ctx);
                validate_money_max(ctx, value, &ceiling)
            }));
        self.max = Some(max);
        self
    }

    /// 将定点数金额字符串无损换算为最小货币单位整数（如 `scale = 2` 时 `"12.34"` -> `Some(1234)`）。
    pub fn parse_minor_units(text: &str, scale: u8) -> Option<i128> {
        let parsed = Decimal::parse(text)?;
        if parsed.frac.len() > usize::from(scale) {
            return None;
        }
        let mut digits = String::with_capacity(parsed.whole.len() + usize::from(scale));
        digits.push_str(&parsed.whole);
        digits.push_str(&parsed.frac);
        for _ in parsed.frac.len()..usize::from(scale) {
            digits.push('0');
        }
        let magnitude = digits.parse::<i128>().ok()?;
        if parsed.negative {
            magnitude.checked_neg()
        } else {
            Some(magnitude)
        }
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let (prepared, raw_value) = self.field.bind(&self.value, ctx);
        let ctx = prepared.ctx();
        let scale = self.scale.load(AtomicOrdering::Relaxed);
        let display = pad_to_scale(&raw_value, scale);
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
        let currency = self
            .currency
            .as_ref()
            .map(|symbol| symbol.get(&ctx))
            .filter(|text| !text.is_empty());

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
        if let Some(min) = &min {
            input = input.data("min", min);
        }
        if let Some(max) = &max {
            input = input.data("max", max);
        }

        let mut wrap = HtmlDiv::new().class(ElementKind::INPUT_WRAP.default_classes());
        if let Some(prefix) = &prepared.field().prefix {
            wrap = wrap.child(affix(prefix.get(&ctx), false));
        } else if let Some(symbol) = currency {
            wrap = wrap.child(affix(Html::text(&symbol), true));
        }
        wrap = wrap.child(input);
        if let Some(suffix) = &prepared.field().suffix {
            wrap = wrap.child(affix(suffix.get(&ctx), false));
        }
        prepared.wrap(wrap.to_html(), FieldChrome::Group, None)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Decimal {
    negative: bool,
    whole: String,
    frac: String,
}

impl Decimal {
    fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        let (negative, unsigned) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let (whole_raw, frac_raw) = match unsigned.split_once('.') {
            Some((w, f)) => {
                if f.is_empty() || f.contains('.') {
                    return None;
                }
                (w, f)
            }
            None => (unsigned, ""),
        };
        if whole_raw.is_empty()
            || !whole_raw.bytes().all(|byte| byte.is_ascii_digit())
            || !frac_raw.bytes().all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        let trimmed_whole = whole_raw.trim_start_matches('0');
        let whole = if trimmed_whole.is_empty() {
            "0".to_string()
        } else {
            trimmed_whole.to_string()
        };
        let is_zero = whole == "0" && frac_raw.bytes().all(|byte| byte == b'0');
        Some(Self {
            negative: negative && !is_zero,
            whole,
            frac: frac_raw.to_string(),
        })
    }

    fn cmp_exact(&self, other: &Self) -> Ordering {
        match (self.negative, other.negative) {
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => self.cmp_magnitude(other),
            (true, true) => other.cmp_magnitude(self),
        }
    }

    fn cmp_magnitude(&self, other: &Self) -> Ordering {
        self.whole
            .len()
            .cmp(&other.whole.len())
            .then_with(|| self.whole.cmp(&other.whole))
            .then_with(|| {
                let len = self.frac.len().max(other.frac.len());
                for idx in 0..len {
                    let a = self.frac.as_bytes().get(idx).copied().unwrap_or(b'0');
                    let b = other.frac.as_bytes().get(idx).copied().unwrap_or(b'0');
                    match a.cmp(&b) {
                        Ordering::Equal => continue,
                        ord => return ord,
                    }
                }
                Ordering::Equal
            })
    }
}

fn validate_money_value(
    ctx: &ClosureCtx<'_>,
    value: Option<&Value>,
    scale: u8,
) -> Result<(), String> {
    let Some(text) = non_empty_text(ctx, value)? else {
        return Ok(());
    };
    let Some(parsed) = Decimal::parse(text) else {
        return Err(ctx.sdui("sdui-rule-money-invalid"));
    };
    if parsed.frac.len() > usize::from(scale) {
        return Err(ctx.sdui_with(
            "sdui-rule-money-scale",
            &[("scale", i64::from(scale).into())],
        ));
    }
    Ok(())
}

fn validate_money_min(
    ctx: &ClosureCtx<'_>,
    value: Option<&Value>,
    floor: &str,
) -> Result<(), String> {
    if floor.is_empty() {
        return Ok(());
    }
    let Some(text) = non_empty_text(ctx, value)? else {
        return Ok(());
    };
    let (Some(actual), Some(bound)) = (Decimal::parse(text), Decimal::parse(floor)) else {
        return Ok(());
    };
    if actual.cmp_exact(&bound) == Ordering::Less {
        return Err(ctx.sdui_with("sdui-rule-money-min", &[("min", floor.into())]));
    }
    Ok(())
}

fn validate_money_max(
    ctx: &ClosureCtx<'_>,
    value: Option<&Value>,
    ceiling: &str,
) -> Result<(), String> {
    if ceiling.is_empty() {
        return Ok(());
    }
    let Some(text) = non_empty_text(ctx, value)? else {
        return Ok(());
    };
    let (Some(actual), Some(bound)) = (Decimal::parse(text), Decimal::parse(ceiling)) else {
        return Ok(());
    };
    if actual.cmp_exact(&bound) == Ordering::Greater {
        return Err(ctx.sdui_with("sdui-rule-money-max", &[("max", ceiling.into())]));
    }
    Ok(())
}

fn non_empty_text<'a>(
    ctx: &ClosureCtx<'_>,
    value: Option<&'a Value>,
) -> Result<Option<&'a str>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) if text.trim().is_empty() => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.as_str())),
        Some(_) => Err(ctx.sdui("sdui-rule-money-invalid")),
    }
}

fn pad_to_scale(value: &str, scale: u8) -> String {
    let Some(parsed) = Decimal::parse(value) else {
        return value.to_owned();
    };
    let places = usize::from(scale);
    if places == 0 || parsed.frac.len() >= places {
        return value.trim().to_owned();
    }
    let sign = if parsed.negative { "-" } else { "" };
    format!("{sign}{}.{:0<places$}", parsed.whole, parsed.frac)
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
