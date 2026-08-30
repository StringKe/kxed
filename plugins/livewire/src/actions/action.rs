use super::Modal;
use crate::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, Color, IntoClosure, Size, Variant,
};
use crate::{Assets, Button, Html, HtmlDiv, ToHtml};
use serde_json::Value;

pub struct Action {
    name: Closure<String>,
    label: Closure<String>,
    key: Option<Closure<String>>,
    modal: Option<Modal>,
    arguments: Closure<Vec<Value>>,
    metadata: Closure<Value>,
    color: Closure<Color>,
    size: Closure<Size>,
    variant: Closure<Variant>,
    disabled: Closure<bool>,
    assets: Assets,
}

impl Action {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            name: name.into_closure(),
            label: Closure::value("Action".to_string()),
            key: None,
            modal: None,
            arguments: Closure::value(Vec::new()),
            metadata: Closure::value(Value::Object(Default::default())),
            color: Closure::value(Color::Primary),
            size: Closure::value(Size::Medium),
            variant: Closure::value(Variant::Filled),
            disabled: Closure::value(false),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);

    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = label.into_closure();
        self
    }

    pub fn key(mut self, key: impl IntoClosure<String>) -> Self {
        self.key = Some(key.into_closure());
        self
    }

    pub fn modal(mut self, modal: Modal) -> Self {
        self.modal = Some(modal);
        self
    }

    pub fn requires_confirmation(self) -> Self {
        self.modal(Modal::make("Confirm action"))
    }

    pub fn arguments(mut self, arguments: impl IntoIterator<Item = Value>) -> Self {
        self.arguments = Closure::value(arguments.into_iter().collect());
        self
    }

    pub fn metadata(mut self, metadata: impl IntoClosure<Value>) -> Self {
        self.metadata = metadata.into_closure();
        self
    }

    pub fn color(mut self, color: impl IntoClosure<Color>) -> Self {
        self.color = color.into_closure();
        self
    }

    pub fn size(mut self, size: impl IntoClosure<Size>) -> Self {
        self.size = size.into_closure();
        self
    }

    pub fn variant(mut self, variant: impl IntoClosure<Variant>) -> Self {
        self.variant = variant.into_closure();
        self
    }

    pub fn disabled(mut self, disabled: impl IntoClosure<bool>) -> Self {
        self.disabled = disabled.into_closure();
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        let name = self.name.get(context);
        let arguments = self.arguments.get(context);
        let metadata = self.metadata.get(context);
        let mut button = Button::make(self.label.get(context))
            .color(self.color.get(context))
            .size(self.size.get(context))
            .variant(self.variant.get(context))
            .disabled_if(self.disabled.get(context));
        if let Some(modal) = &self.modal {
            button = button.alpine("x-on:click", "open=true");
            let key = self
                .key
                .as_ref()
                .map(|key| key.get(context))
                .unwrap_or_else(|| name.clone());
            return HtmlDiv::new()
                .class("kxed-action")
                .data("livewire-key", format!("action:{key}"))
                .attr("x-data", "{open:false}")
                .child(button.render_with_context(context))
                .child(modal.render_with_context(context, &name, arguments, metadata))
                .to_html()
                .with_assets(&self.assets);
        }
        button
            .action(name)
            .arguments(arguments)
            .metadata(metadata)
            .render_with_context(context)
            .with_assets(&self.assets)
    }
}
