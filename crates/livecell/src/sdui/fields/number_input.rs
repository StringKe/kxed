use crate::sdui::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::sdui::{Html, HtmlInput, ToHtml};

pub struct NumberInput {
    pub(super) field: Field,
    value: Closure<String>,
    min: Option<Closure<String>>,
    max: Option<Closure<String>>,
    step: Option<Closure<String>>,
}

impl NumberInput {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::TEXT_INPUT),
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
        self.min = Some(value.into_closure());
        self
    }

    pub fn max(mut self, value: impl IntoClosure<String>) -> Self {
        self.max = Some(value.into_closure());
        self
    }

    pub fn step(mut self, value: impl IntoClosure<String>) -> Self {
        self.step = Some(value.into_closure());
        self
    }

    pub fn integer(self) -> Self {
        self.step("1")
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let (prepared, value) = self.field.bind(&self.value, ctx);
        let ctx = prepared.ctx();
        let value = match &self.step {
            Some(step) => pad_to_step(&value, &step.get(&ctx)),
            None => value,
        };
        let mut input = HtmlInput::new()
            .with_attributes(prepared.control_attributes())
            .id(&prepared.name)
            .r#type("number")
            .name(&prepared.name)
            .value(&value);
        if !self.rule_declares("inputmode") {
            input = input.inputmode("decimal");
        }
        match &self.step {
            Some(step) => input = input.step(step.get(&ctx)),
            None if !self.rule_declares("step") => input = input.step("any"),
            None => {}
        }
        if let Some(min) = &self.min {
            input = input.min(min.get(&ctx));
        }
        if let Some(max) = &self.max {
            input = input.max(max.get(&ctx));
        }
        prepared.wrap(input.to_html(), FieldChrome::Input, None)
    }

    /// 规则声明过的约束不被组件默认值覆盖：`Rule::integer()` 声明 step="1" 后若再写 step="any" 会让浏览器放行 1.5，而服务端仍拒绝，两侧结论分叉。
    fn rule_declares(&self, attribute: &str) -> bool {
        self.field.rules.iter().any(|rule| {
            rule.html_attributes()
                .iter()
                .any(|(name, _)| *name == attribute)
        })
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
