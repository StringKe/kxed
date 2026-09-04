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
    step: Closure<String>,
}

impl NumberInput {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::TEXT_INPUT),
            value: Closure::value(String::new()),
            min: None,
            max: None,
            step: Closure::value("any".to_string()),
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
        self.step = value.into_closure();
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
            .inputmode("decimal")
            .name(&prepared.name)
            .value(&value)
            .step(self.step.get(&ctx));
        if let Some(min) = &self.min {
            input = input.min(min.get(&ctx));
        }
        if let Some(max) = &self.max {
            input = input.max(max.get(&ctx));
        }
        prepared.wrap(input.to_html(), FieldChrome::Input, None)
    }
}

field_builders!(NumberInput);
