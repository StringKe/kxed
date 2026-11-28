//! Group：不带任何 chrome 的分组容器，只负责把一组组件收进一个栅格单元并统一控制可见性。

use super::span::{span_declarations, style_attribute};
use crate::sdui::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, ColumnSpan, ElementKind, IntoClosure,
    IntoSchema, Schema, SchemaSource,
};
use crate::sdui::{Assets, Html, HtmlDiv, ToHtml};

pub struct Group {
    schema: SchemaSource,
    visible: Closure<bool>,
    span: ColumnSpan,
    assets: Assets,
}

impl Group {
    pub fn make() -> Self {
        Self {
            schema: Schema::new().into_schema(),
            visible: Closure::value(true),
            span: ColumnSpan::default(),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);
    crate::sdui::layouts::layout_span_builders!(span);

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }

    pub fn visible(mut self, visible: impl IntoClosure<bool>) -> Self {
        self.visible = visible.into_closure();
        self
    }

    pub fn hidden(self) -> Self {
        self.hidden_if(true)
    }

    pub fn hidden_if(mut self, hidden: impl IntoClosure<bool>) -> Self {
        let hidden = hidden.into_closure();
        self.visible = Closure::new(move |ctx| !hidden.get(ctx));
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        if !self.visible.get(ctx) {
            return Html::default();
        }
        let mut group = HtmlDiv::new().class(ElementKind::GROUP.default_classes());
        if let Some(style) = style_attribute(span_declarations(&self.span, ctx)) {
            group = group.attr("style", style);
        }
        group
            .child(self.schema.get(ctx).render(ctx))
            .to_html()
            .with_assets(&self.assets)
    }
}

impl Default for Group {
    fn default() -> Self {
        Self::make()
    }
}
