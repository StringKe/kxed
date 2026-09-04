use crate::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::{Html, HtmlInput, ToHtml};

pub struct Slider {
    pub(super) field: Field,
    value: Closure<String>,
    min: Closure<String>,
    max: Closure<String>,
    step: Closure<String>,
}

impl Slider {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::SLIDER),
            value: Closure::value("0".to_string()),
            min: Closure::value("0".to_string()),
            max: Closure::value("100".to_string()),
            step: Closure::value("1".to_string()),
        }
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = value.into_closure();
        self
    }

    pub fn min(mut self, min: impl IntoClosure<String>) -> Self {
        self.min = min.into_closure();
        self
    }

    pub fn max(mut self, max: impl IntoClosure<String>) -> Self {
        self.max = max.into_closure();
        self
    }

    pub fn step(mut self, step: impl IntoClosure<String>) -> Self {
        self.step = step.into_closure();
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        let (prepared, value) = self.field.bind(&self.value, context);
        let ctx = prepared.ctx();
        let input = HtmlInput::new()
            .with_attributes(prepared.control_attributes())
            .id(&prepared.name)
            .r#type("range")
            .name(&prepared.name)
            .value(&value)
            .min(self.min.get(&ctx))
            .max(self.max.get(&ctx))
            .step(self.step.get(&ctx));
        prepared.wrap(input.to_html(), FieldChrome::Group, None)
    }
}

field_builders!(Slider);
