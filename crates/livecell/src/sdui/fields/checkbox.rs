use crate::sdui::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    ChoiceControlKind, Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::sdui::{Html, HtmlInput, ToHtml};

pub struct Checkbox {
    pub(super) field: Field,
    checked: Closure<bool>,
}

impl Checkbox {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::CHECKBOX),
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

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let (prepared, checked) = self.field.bind_bool(&self.checked, ctx);
        let mut input = HtmlInput::new()
            .with_attributes(prepared.choice_control_attributes(ChoiceControlKind::Checkbox))
            .id(&prepared.name)
            .r#type("checkbox")
            .name(&prepared.name);
        if checked {
            input = input.checked();
        }
        prepared.wrap(
            input.to_html(),
            FieldChrome::Boolean,
            Some(ElementKind::CHECKBOX_FIELD.default_classes()),
        )
    }
}

field_builders!(Checkbox);
