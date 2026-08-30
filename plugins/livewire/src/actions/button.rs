use crate::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, Color, ElementKind, IntoClosure,
    Size, Variant,
};
use crate::{Assets, Html, HtmlAttributes, HtmlButton, ToHtml};
use serde_json::Value;

pub struct Button {
    label: Closure<String>,
    action: Closure<String>,
    extra_classes: Vec<Closure<String>>,
    button_type: Closure<String>,
    color: Closure<Color>,
    size: Closure<Size>,
    variant: Closure<Variant>,
    disabled: Closure<bool>,
    arguments: Closure<Vec<Value>>,
    metadata: Closure<Value>,
    alpine: Vec<(Closure<String>, Closure<String>)>,
    assets: Assets,
}

impl Button {
    pub fn make(label: impl IntoClosure<String>) -> Self {
        Self {
            label: label.into_closure(),
            action: Closure::value(String::new()),
            extra_classes: Vec::new(),
            button_type: Closure::value("button".to_string()),
            color: Closure::value(Color::Primary),
            size: Closure::value(Size::Medium),
            variant: Closure::value(Variant::Filled),
            disabled: Closure::value(false),
            arguments: Closure::value(Vec::new()),
            metadata: Closure::value(Value::Object(Default::default())),
            alpine: Vec::new(),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);

    pub fn action(mut self, action: impl IntoClosure<String>) -> Self {
        self.action = action.into_closure();
        self
    }

    pub fn arguments(mut self, arguments: impl IntoIterator<Item = Value>) -> Self {
        self.arguments = Closure::value(arguments.into_iter().collect());
        self
    }

    pub fn arguments_with(mut self, arguments: impl IntoClosure<Vec<Value>>) -> Self {
        self.arguments = arguments.into_closure();
        self
    }

    pub fn metadata(mut self, metadata: impl IntoClosure<Value>) -> Self {
        self.metadata = metadata.into_closure();
        self
    }

    pub fn alpine(
        mut self,
        directive: impl IntoClosure<String>,
        expression: impl IntoClosure<String>,
    ) -> Self {
        self.alpine
            .push((directive.into_closure(), expression.into_closure()));
        self
    }

    pub fn class(mut self, classes: impl IntoClosure<String>) -> Self {
        self.extra_classes.push(classes.into_closure());
        self
    }

    pub fn button_type(mut self, button_type: impl IntoClosure<String>) -> Self {
        self.button_type = button_type.into_closure();
        self
    }

    pub fn submit(self) -> Self {
        self.button_type("submit")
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

    pub fn outlined(self) -> Self {
        self.variant(Variant::Outlined)
    }

    pub fn ghost(self) -> Self {
        self.variant(Variant::Ghost)
    }

    pub fn disabled(self) -> Self {
        self.disabled_if(true)
    }

    pub fn disabled_if(mut self, disabled: impl IntoClosure<bool>) -> Self {
        self.disabled = disabled.into_closure();
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let mut attributes = HtmlAttributes::new().class(ElementKind::Button.default_classes());
        for class in &self.extra_classes {
            attributes = attributes.class(class.get(ctx));
        }
        attributes = attributes
            .class(self.color.get(ctx).class())
            .class(self.size.get(ctx).class());
        if let Some(variant) = self.variant.get(ctx).class() {
            attributes = attributes.class(variant);
        }
        let mut button = HtmlButton::new()
            .with_attributes(attributes)
            .r#type(&self.button_type.get(ctx))
            .child(Html::text(&self.label.get(ctx)));
        let action = self.action.get(ctx);
        if !action.is_empty() {
            button = button.data("livewire-click", action);
            let arguments = self.arguments.get(ctx);
            if !arguments.is_empty() {
                button = button.data(
                    "livewire-params",
                    serde_json::to_string(&arguments).expect("button arguments serialize"),
                );
            }
            let metadata = self.metadata.get(ctx);
            if metadata
                .as_object()
                .is_some_and(|values| !values.is_empty())
            {
                button = button.data(
                    "livewire-metadata",
                    serde_json::to_string(&metadata).expect("button metadata serializes"),
                );
            }
        }
        if self.disabled.get(ctx) {
            button = button.disabled();
        }
        for (directive, expression) in &self.alpine {
            button = button.attr(directive.get(ctx), expression.get(ctx));
        }
        button.to_html().with_assets(&self.assets)
    }
}
