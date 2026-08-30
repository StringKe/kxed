use crate::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, Color, ElementKind, IntoClosure,
};
use crate::{Assets, Html, HtmlA, HtmlAttributes, ToHtml};

pub struct Link {
    label: Closure<String>,
    url: Closure<String>,
    extra_classes: Vec<Closure<String>>,
    external: Closure<bool>,
    color: Closure<Color>,
    target: Option<Closure<String>>,
    rel: Option<Closure<String>>,
    assets: Assets,
}

impl Link {
    pub fn make(label: impl IntoClosure<String>, url: impl IntoClosure<String>) -> Self {
        Self {
            label: label.into_closure(),
            url: url.into_closure(),
            extra_classes: Vec::new(),
            external: Closure::value(false),
            color: Closure::value(Color::Primary),
            target: None,
            rel: None,
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);

    pub fn class(mut self, classes: impl IntoClosure<String>) -> Self {
        self.extra_classes.push(classes.into_closure());
        self
    }

    pub fn color(mut self, color: impl IntoClosure<Color>) -> Self {
        self.color = color.into_closure();
        self
    }

    pub fn external(self) -> Self {
        self.external_if(true)
    }

    pub fn external_if(mut self, external: impl IntoClosure<bool>) -> Self {
        self.external = external.into_closure();
        self
    }

    pub fn target(mut self, target: impl IntoClosure<String>) -> Self {
        self.target = Some(target.into_closure());
        self
    }

    pub fn rel(mut self, rel: impl IntoClosure<String>) -> Self {
        self.rel = Some(rel.into_closure());
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let mut attributes = HtmlAttributes::new().class(ElementKind::Link.default_classes());
        for class in &self.extra_classes {
            attributes = attributes.class(class.get(ctx));
        }
        let mut link = HtmlA::new()
            .with_attributes(attributes)
            .class(self.color.get(ctx).class())
            .href(&self.url.get(ctx))
            .child(Html::text(&self.label.get(ctx)));
        if let Some(target) = &self.target {
            link = link.target(target.get(ctx));
        }
        if let Some(rel) = &self.rel {
            link = link.rel(rel.get(ctx));
        }
        if !self.external.get(ctx) {
            link = link.data("livewire-navigate", "");
        }
        link.to_html().with_assets(&self.assets)
    }
}
