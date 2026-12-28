//! NumberInput 字段：使用 `type="text" inputmode="decimal"` 搭配 Mantine 风格右侧步进按钮组，
//! 不用浏览器原生 `<input type="number">`，避免微调箭头与滚轮误触。十进制加减由 `web/src/components/number-input/number-input.ts` 精确执行。

use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, IntoClosure,
    field::{Field, FieldChrome, FieldConstraint},
    field_api::field_builders,
};
use crate::sdui::{AttrBag, AttrBagExt, PreEscaped, RenderSink, RenderSsr, view};

const NUMBER_CONTROLS: ElementKind = ElementKind::new("kxed-number-controls");
const NUMBER_STEP_UP: ElementKind = ElementKind::new("kxed-number-step kxed-number-step-up");
const NUMBER_STEP_DOWN: ElementKind = ElementKind::new("kxed-number-step kxed-number-step-down");

pub struct NumberInput {
    pub(super) field: Field,
    value: Closure<String>,
    min: Option<Closure<String>>,
    max: Option<Closure<String>>,
    step: Option<Closure<String>>,
    controls: bool,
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
            controls: true,
        }
    }

    /// 去掉右侧加减键，同 Mantine NumberInput 的 `hideControls`；键盘上下键仍按 `step` 加减。
    pub fn without_controls(mut self) -> Self {
        self.controls = false;
        self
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

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let (prepared, value) = self.field.bind(&self.value, ctx);
        if crate::sdui::schema::nested::collecting(ctx) {
            return;
        }
        let ctx = prepared.ctx();
        let interactive = prepared.field().is_interactive(&ctx);
        let readonly = prepared.field().readonly.get(&ctx);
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
        let mut input = prepared
            .control_attributes()
            .id(&prepared.name)
            .attr("type", "text")
            .attr("autocomplete", "off")
            .name(&prepared.name)
            .attr("value", &value);
        if !self.rule_declares("inputmode") {
            // 整数字段弹纯数字键盘，没有小数点键。
            let mode = if self.field.has_integer_constraint() {
                "numeric"
            } else {
                "decimal"
            };
            input = input.attr("inputmode", mode);
        }
        match &authored_step {
            Some(step) => input = input.attr("step", step),
            None if !self.rule_declares("step") => input = input.attr("step", "any"),
            None => {}
        }
        if let Some(min) = &self.min {
            input = input.attr("min", min.get(&ctx));
        }
        if let Some(max) = &self.max {
            input = input.attr("max", max.get(&ctx));
        }

        let mut up_attrs = AttrBag::new()
            .attr("type", "button")
            .class(NUMBER_STEP_UP.default_classes())
            .attr("tabindex", "-1")
            .data("kxed-number-step", "up")
            .aria("label", ctx.sdui("sdui-number-increase"));
        let mut down_attrs = AttrBag::new()
            .attr("type", "button")
            .class(NUMBER_STEP_DOWN.default_classes())
            .attr("tabindex", "-1")
            .data("kxed-number-step", "down")
            .aria("label", ctx.sdui("sdui-number-decrease"));
        if !interactive {
            up_attrs = up_attrs.boolean("disabled", true);
            down_attrs = down_attrs.boolean("disabled", true);
        }

        let mut wrap_attrs = AttrBag::new()
            .class(ElementKind::INPUT_WRAP.default_classes())
            .data("livecell-number-input", "");
        if let Some(min) = &effective_min {
            wrap_attrs = wrap_attrs.data("min", min);
        }
        if let Some(max) = &effective_max {
            wrap_attrs = wrap_attrs.data("max", max);
        }
        if let Some(step) = &effective_step {
            wrap_attrs = wrap_attrs.data("step", step);
        }
        let prefix = prepared.field().prefix.as_ref().map(|p| p.get(&ctx));
        let suffix = prepared.field().suffix.as_ref().map(|s| s.get(&ctx));

        let control = view! {
            <div ..wrap_attrs>
                {prefix.as_deref().map(|p| view! {
                    <span class={ElementKind::AFFIX.default_classes()}>{PreEscaped(p)}</span>
                })}
                <input ..input>
                {suffix.as_deref().map(|s| view! {
                    <span class={ElementKind::AFFIX.default_classes()}>{PreEscaped(s)}</span>
                })}
                @if self.controls && !readonly {
                    <div class={NUMBER_CONTROLS.default_classes()}>
                        <button ..&up_attrs>{chevron(true)}</button>
                        <button ..&down_attrs>{chevron(false)}</button>
                    </div>
                }
            </div>
        };
        prepared.wrap_control(
            FieldChrome::Group,
            |s| {
                crate::sdui::bundles::push_form_widgets(s);
                control.render_to(s);
            },
            sink,
        );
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

fn chevron(up: bool) -> PreEscaped<String> {
    if up {
        crate::sdui::icons::chevron_up()
    } else {
        crate::sdui::icons::chevron_down()
    }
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
    use crate::Locale;
    use crate::sdui::SchemaComponentExt;
    use crate::sdui::schema::ClosureCtx;

    #[test]
    fn suffix_precedes_the_stepper_column_which_stays_out_of_tab_order() {
        let html = NumberInput::make("qty")
            .suffix("kg")
            .render_schema_to_string(&ClosureCtx::empty());
        let suffix = html.find("kg").expect("suffix");
        let controls = html.find("kxed-number-controls").expect("controls");
        assert!(suffix < controls, "{html}");
        assert_eq!(html.matches("tabindex=\"-1\"").count(), 2, "{html}");
        assert!(html.contains("<path d=\"m18 15-6-6-6 6\"/>"), "{html}");
        assert!(html.contains("<path d=\"m6 9 6 6 6-6\"/>"), "{html}");
    }

    #[test]
    fn hidden_controls_leave_only_the_input() {
        let html = NumberInput::make("qty")
            .without_controls()
            .render_schema_to_string(&ClosureCtx::empty());
        assert!(html.contains("data-livecell-number-input"), "{html}");
        assert!(!html.contains("kxed-number-controls"), "{html}");
        assert!(!html.contains("data-kxed-number-step"), "{html}");
    }

    #[test]
    fn stepper_aria_labels_follow_locale() {
        let field = NumberInput::make("qty");

        let zh = Locale::parse("zh-CN").unwrap();
        let zh_html = field.render_schema_to_string(&ClosureCtx::empty().with_language(&zh, None));
        assert!(zh_html.contains("aria-label=\"增加\""), "{zh_html}");
        assert!(zh_html.contains("aria-label=\"减少\""), "{zh_html}");

        let en = Locale::parse("en").unwrap();
        let en_html = field.render_schema_to_string(&ClosureCtx::empty().with_language(&en, None));
        assert!(en_html.contains("aria-label=\"Increase\""), "{en_html}");
        assert!(en_html.contains("aria-label=\"Decrease\""), "{en_html}");
    }
}
