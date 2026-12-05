//! NumberInput 字段：使用 `type="text" inputmode="decimal"` 搭配 Mantine 风格右侧步进按钮组，
//! 彻底去除浏览器原生 `<input type="number">` 微调箭头与滚轮误触，十进制加减由 `custom-slider-number.ts` 精确执行。

use crate::sdui::schema::{
    field::{Field, FieldChrome, FieldConstraint},
    field_api::field_builders,
    Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::sdui::{Html, HtmlButton, HtmlDiv, HtmlInput, HtmlSpan, ToHtml};

const NUMBER_CONTROLS: ElementKind = ElementKind::new("kxed-number-controls");
const NUMBER_STEP_UP: ElementKind = ElementKind::new("kxed-number-step kxed-number-step-up");
const NUMBER_STEP_DOWN: ElementKind = ElementKind::new("kxed-number-step kxed-number-step-down");

const CHEVRON_FRAME: &str = "viewBox=\"0 0 16 16\" width=\"1em\" height=\"1em\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.8\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\"";

pub struct NumberInput {
    pub(super) field: Field,
    value: Closure<String>,
    min: Option<Closure<String>>,
    max: Option<Closure<String>>,
    step: Option<Closure<String>>,
}

impl NumberInput {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, ElementKind::TEXT_INPUT);
        field.assets = std::mem::take(&mut field.assets)
            .styles([crate::sdui::style!(file: "assets/number-input.css")]);
        field.set_constraint(FieldConstraint::Numeric);
        Self {
            field,
            value: Closure::value(String::new()),
            min: None,
            max: None,
            step: None,
        }
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = value.into_closure();
        self
    }

    pub fn min(mut self, value: impl IntoClosure<String>) -> Self {
        let min = value.into_closure();
        self.field
            .set_constraint(FieldConstraint::MinValue(min.clone()));
        self.min = Some(min);
        self
    }

    pub fn max(mut self, value: impl IntoClosure<String>) -> Self {
        let max = value.into_closure();
        self.field
            .set_constraint(FieldConstraint::MaxValue(max.clone()));
        self.max = Some(max);
        self
    }

    pub fn step(mut self, value: impl IntoClosure<String>) -> Self {
        let step = value.into_closure();
        self.field.remove_integer_constraint();
        self.field.set_constraint(FieldConstraint::Step {
            step: step.clone(),
            base: None,
        });
        self.step = Some(step);
        self
    }

    pub fn integer(mut self) -> Self {
        self.step = Some(Closure::value("1".to_string()));
        self.field.remove_step_constraint();
        self.field.set_constraint(FieldConstraint::Integer);
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let (prepared, value) = self.field.bind(&self.value, ctx);
        let ctx = prepared.ctx();
        let interactive = prepared.field().is_interactive(&ctx);
        let authored_step = self.step.as_ref().map(|step| step.get(&ctx));
        let effective_step = authored_step
            .clone()
            .or_else(|| self.rule_attribute("step"));
        let effective_min = self
            .min
            .as_ref()
            .map(|min| min.get(&ctx))
            .or_else(|| self.rule_attribute("min"));
        let effective_max = self
            .max
            .as_ref()
            .map(|max| max.get(&ctx))
            .or_else(|| self.rule_attribute("max"));

        let value = match &authored_step {
            Some(step) => pad_to_step(&value, step),
            None => value,
        };
        let mut input = HtmlInput::new()
            .with_attributes(prepared.control_attributes())
            .id(&prepared.name)
            .r#type("text")
            .autocomplete("off")
            .name(&prepared.name)
            .value(&value);
        if !self.rule_declares("inputmode") {
            input = input.inputmode("decimal");
        }
        match &authored_step {
            Some(step) => input = input.step(step),
            None if !self.rule_declares("step") => input = input.step("any"),
            None => {}
        }
        if let Some(min) = &self.min {
            input = input.min(min.get(&ctx));
        }
        if let Some(max) = &self.max {
            input = input.max(max.get(&ctx));
        }

        let mut up = HtmlButton::new()
            .r#type("button")
            .class(NUMBER_STEP_UP.default_classes())
            .attr("tabindex", "-1")
            .data("kxed-number-step", "up")
            .aria("label", ctx.sdui("sdui-number-increase"))
            .child(chevron(true));
        let mut down = HtmlButton::new()
            .r#type("button")
            .class(NUMBER_STEP_DOWN.default_classes())
            .attr("tabindex", "-1")
            .data("kxed-number-step", "down")
            .aria("label", ctx.sdui("sdui-number-decrease"))
            .child(chevron(false));
        if !interactive {
            up = up.disabled();
            down = down.disabled();
        }
        let controls = HtmlDiv::new()
            .class(NUMBER_CONTROLS.default_classes())
            .child(up)
            .child(down);

        let mut wrap = HtmlDiv::new()
            .class(ElementKind::INPUT_WRAP.default_classes())
            .data("livecell-number-input", "");
        if let Some(min) = &effective_min {
            wrap = wrap.data("min", min);
        }
        if let Some(max) = &effective_max {
            wrap = wrap.data("max", max);
        }
        if let Some(step) = &effective_step {
            wrap = wrap.data("step", step);
        }
        if let Some(prefix) = &prepared.field().prefix {
            wrap = wrap.child(affix(prefix.get(&ctx)));
        }
        wrap = wrap.child(input).child(controls);
        if let Some(suffix) = &prepared.field().suffix {
            wrap = wrap.child(affix(suffix.get(&ctx)));
        }
        prepared.wrap(wrap.to_html(), FieldChrome::Group, None)
    }

    fn rule_declares(&self, attribute: &str) -> bool {
        self.rule_attribute(attribute).is_some()
    }

    fn rule_attribute(&self, attribute: &str) -> Option<String> {
        self.field.rules.iter().find_map(|rule| {
            rule.html_attributes()
                .into_iter()
                .find(|(name, _)| *name == attribute)
                .map(|(_, value)| value)
        })
    }
}

fn chevron(up: bool) -> Html {
    let path = if up { "M4 10l4-4 4 4" } else { "M4 6l4 4 4-4" };
    Html::dangerously_from_raw(format!("<svg {CHEVRON_FRAME}><path d=\"{path}\"/></svg>"))
}

fn affix(content: Html) -> Html {
    HtmlSpan::new()
        .class(ElementKind::AFFIX.default_classes())
        .child(content)
        .to_html()
}

/// 金额类字段声明 step="0.01" 就是在说小数位固定为两位：`8.0` 与 `8` 都显示成 `8.00`，与列表里的 `¥8.00` 同一写法。
/// 只补零，不做四舍五入，非数字文本原样保留。
fn pad_to_step(value: &str, step: &str) -> String {
    let places = step
        .split_once('.')
        .map_or(0, |(_, fraction)| fraction.len());
    let digits = value.strip_prefix('-').unwrap_or(value);
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let numeric = !whole.is_empty() && whole.bytes().all(|byte| byte.is_ascii_digit());
    if places == 0 || !numeric || !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
        return value.to_owned();
    }
    if fraction.len() >= places {
        return value.to_owned();
    }
    let sign = if value.starts_with('-') { "-" } else { "" };
    format!("{sign}{whole}.{fraction:0<places$}")
}

field_builders!(NumberInput);

#[cfg(test)]
mod tests {
    use super::NumberInput;
    use crate::sdui::schema::ClosureCtx;
    use crate::Locale;

    #[test]
    fn stepper_aria_labels_follow_locale() {
        let field = NumberInput::make("qty");

        let zh = Locale::parse("zh-CN").unwrap();
        let zh_html = field
            .render_with_context(&ClosureCtx::empty().with_language(&zh, None))
            .into_string();
        assert!(zh_html.contains("aria-label=\"增加\""), "{zh_html}");
        assert!(zh_html.contains("aria-label=\"减少\""), "{zh_html}");

        let en = Locale::parse("en").unwrap();
        let en_html = field
            .render_with_context(&ClosureCtx::empty().with_language(&en, None))
            .into_string();
        assert!(en_html.contains("aria-label=\"Increase\""), "{en_html}");
        assert!(en_html.contains("aria-label=\"Decrease\""), "{en_html}");
    }
}
