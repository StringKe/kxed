use crate::schema::{
    field::{Field, FieldChrome},
    field_api::{
        field_alpine_builders, field_asset_builders, field_class_builders,
        field_visibility_builders,
    },
    Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::{Html, HtmlP, ToHtml};

pub struct Placeholder {
    pub(super) field: Field,
    content: Closure<Html>,
}

impl Placeholder {
    field_class_builders!();
    field_visibility_builders!();
    field_alpine_builders!();
    field_asset_builders!();

    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, ElementKind::PLACEHOLDER);
        // 只读展示不是控件，不需要由字段名推导的默认 label。
        field.label = Some(Closure::value(String::new()));
        Self {
            field,
            content: Closure::value(Html::default()),
        }
    }

    pub fn content(mut self, content: impl IntoClosure<String>) -> Self {
        let content = content.into_closure();
        self.content = Closure::new(move |context| Html::text(&content.get(context)));
        self
    }

    pub fn content_html(mut self, content: impl IntoClosure<Html>) -> Self {
        self.content = content.into_closure();
        self
    }

    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.field.label = Some(label.into_closure());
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

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        let prepared = self.field.prepare(context);
        let content = self.content.get(&prepared.ctx());
        let attributes = prepared.control_attributes();
        prepared.wrap(
            HtmlP::new()
                .with_attributes(attributes)
                .child(content)
                .to_html(),
            FieldChrome::Group,
            None,
        )
    }
}
