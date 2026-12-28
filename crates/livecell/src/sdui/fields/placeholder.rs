use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, IntoClosure,
    field::{AsField, Field, FieldChrome},
    field_api::{
        field_alpine_builders, field_asset_builders, field_class_builders, field_layout_builders,
        field_slot_builders, field_visibility_builders,
    },
};
use crate::sdui::{PreEscaped, RenderSink, escape_text_into, view};

pub struct Placeholder {
    pub(super) field: Field,
    content: Closure<PreEscaped<String>>,
}

impl AsField for Placeholder {
    fn as_field(&self) -> &Field {
        &self.field
    }
}

impl Placeholder {
    field_class_builders!();
    field_visibility_builders!();
    field_layout_builders!();
    field_slot_builders!();
    field_alpine_builders!();
    field_asset_builders!();

    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, ElementKind::PLACEHOLDER);
        // 只读展示不是控件，不需要由字段名推导的默认 label。
        field.label = Some(Closure::value(String::new()));
        Self {
            field,
            content: Closure::value(PreEscaped(String::new())),
        }
    }

    pub fn content(mut self, content: impl IntoClosure<String>) -> Self {
        let content = content.into_closure();
        self.content = Closure::new(move |ctx| {
            let mut out = String::new();
            escape_text_into(&mut out, &content.get(ctx));
            PreEscaped(out)
        });
        self
    }

    pub fn content_html(mut self, content: impl IntoClosure<PreEscaped<String>>) -> Self {
        self.content = content.into_closure();
        self
    }

    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.field.label = Some(label.into_closure());
        self
    }

    pub fn hidden_label(self) -> Self {
        self.hidden_label_if(true)
    }

    pub fn hidden_label_if(mut self, hidden: impl IntoClosure<bool>) -> Self {
        self.field.hidden_label = hidden.into_closure();
        self
    }

    pub fn inline_label(self) -> Self {
        self.inline_label_if(true)
    }

    pub fn inline_label_if(mut self, inline: impl IntoClosure<bool>) -> Self {
        self.field.inline_label = inline.into_closure();
        self
    }

    pub fn helper_text(mut self, text: impl IntoClosure<String>) -> Self {
        self.field.helper_text = Some(text.into_closure());
        self
    }

    pub fn hint(mut self, hint: impl IntoClosure<String>) -> Self {
        self.field.hint = Some(hint.into_closure());
        self
    }

    pub fn extra_attribute(
        mut self,
        name: impl IntoClosure<String>,
        value: impl IntoClosure<String>,
    ) -> Self {
        self.field
            .extra_attributes
            .push((name.into_closure(), value.into_closure()));
        self
    }

    pub fn extra_content_attribute(
        mut self,
        name: impl IntoClosure<String>,
        value: impl IntoClosure<String>,
    ) -> Self {
        self.field
            .extra_input_attributes
            .push((name.into_closure(), value.into_closure()));
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let prepared = self.field.prepare(ctx);
        let content = self.content.get(&prepared.ctx());
        let attributes = prepared.control_attributes();
        prepared.wrap(
            view! { <p ..attributes>{content}</p> },
            FieldChrome::Group,
            None,
            sink,
        );
    }
}
