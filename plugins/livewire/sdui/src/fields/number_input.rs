use crate::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::{Html, HtmlInput, ToHtml};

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

    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        let (prepared, value) = self.field.bind(&self.value, context);
        let ctx = prepared.ctx();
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

    /// 规则已经写过的约束不再被组件默认值盖掉：`Rule::integer()` 声明 step="1" 之后
    /// 再写 step="any" 会让浏览器放行 1.5，而服务端仍然拒绝，两侧结论就分叉了。
    fn rule_declares(&self, attribute: &str) -> bool {
        self.field.rules.iter().any(|rule| {
            rule.html_attributes()
                .iter()
                .any(|(name, _)| *name == attribute)
        })
    }
}

field_builders!(NumberInput);
