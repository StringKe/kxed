use crate::sdui::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    ChoiceControlKind, Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::sdui::{view, AttrBagExt, RenderSink};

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

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let (prepared, checked) = self.field.bind_bool(&self.checked, ctx);
        if crate::sdui::schema::nested::collecting(ctx) {
            return;
        }
        let mut attrs = prepared
            .choice_control_attributes(ChoiceControlKind::Checkbox)
            .id(&prepared.name)
            .attr("type", "checkbox")
            .name(&prepared.name);
        if checked {
            attrs = attrs.boolean("checked", true);
        }
        prepared.wrap(
            view! { <input ..attrs> },
            FieldChrome::Boolean,
            Some(ElementKind::CHECKBOX_FIELD.default_classes()),
            sink,
        );
    }
}

field_builders!(Checkbox);
