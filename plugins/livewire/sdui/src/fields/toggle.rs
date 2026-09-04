use crate::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::{Html, HtmlInput, ToHtml};

pub struct Toggle {
    pub(super) field: Field,
    checked: Closure<bool>,
}

impl Toggle {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::TOGGLE),
            checked: Closure::value(false),
        }
    }

    pub fn checked(mut self, checked: impl IntoClosure<bool>) -> Self {
        self.checked = checked.into_closure();
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        let (prepared, checked) = self.field.bind_bool(&self.checked, context);
        let mut input = HtmlInput::new()
            .with_attributes(prepared.control_attributes())
            .id(&prepared.name)
            .r#type("checkbox")
            .name(&prepared.name)
            .role("switch");
        if checked {
            input = input.checked();
        }
        prepared.wrap(
            input.to_html(),
            FieldChrome::Boolean,
            Some(ElementKind::TOGGLE_FIELD.default_classes()),
        )
    }
}

field_builders!(Toggle);
