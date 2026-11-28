use crate::sdui::schema::{
    field::Field,
    field_api::{
        field_alpine_builders, field_asset_builders, field_class_builders,
        field_input_attribute_builders, field_live_builders, field_visibility_builders,
    },
    Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::sdui::{Html, HtmlInput, ToHtml};

pub struct Hidden {
    pub(super) field: Field,
    value: Closure<String>,
}

impl Hidden {
    field_class_builders!();
    field_input_attribute_builders!();
    field_live_builders!();
    field_visibility_builders!();
    field_alpine_builders!();
    field_asset_builders!();

    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::INPUT),
            value: Closure::value(String::new()),
        }
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = value.into_closure();
        self
    }

    pub fn disabled(self) -> Self {
        self.disabled_if(true)
    }

    pub fn disabled_if(mut self, disabled: impl IntoClosure<bool>) -> Self {
        self.field.disabled = disabled.into_closure();
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let (prepared, value) = self.field.bind(&self.value, ctx);
        prepared.lock();
        if !self.field.visible.get(&prepared.ctx()) {
            return Html::default();
        }
        HtmlInput::new()
            .with_attributes(
                prepared
                    .control_attributes()
                    .without("data-livecell-restore"),
            )
            .id(&prepared.name)
            .r#type("hidden")
            .name(&prepared.name)
            .value(&value)
            .to_html()
            .with_assets(&self.field.assets)
    }
}
