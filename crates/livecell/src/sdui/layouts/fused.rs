//! FusedGroup：把若干控件熔接成一个视觉整体，效果全部由 CSS 完成，服务端只给外壳一个 class。
//! 熔接把多个控件呈现为一个控件，屏幕阅读器需要一个 group 名字才说得清它们是一组，`label` 因此写成 `aria-label`，没有 label 时不写空属性。

use super::span::{layouts_style, span_declarations, style_attribute};
use crate::sdui::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, ColumnSpan, ElementKind, IntoClosure,
    IntoSchema, Schema, SchemaSource,
};
use crate::sdui::{Assets, Html, HtmlDiv, ToHtml};

pub struct FusedGroup {
    label: Option<Closure<String>>,
    schema: SchemaSource,
    children: Vec<Html>,
    visible: Closure<bool>,
    span: ColumnSpan,
    assets: Assets,
}

impl FusedGroup {
    pub fn make() -> Self {
        Self {
            label: None,
            schema: Schema::new().into_schema(),
            children: Vec::new(),
            visible: Closure::value(true),
            span: ColumnSpan::default(),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);
    crate::sdui::layouts::layout_span_builders!(span);

    /// 整组的无障碍名字，写成 `aria-label`。
    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = Some(label.into_closure());
        self
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }

    pub fn child(mut self, child: impl Into<Html>) -> Self {
        self.children.push(child.into());
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = Html>) -> Self {
        self.children.extend(children);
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
        let mut group = HtmlDiv::new()
            .class(ElementKind::FUSED_GROUP.default_classes())
            .role("group");
        if let Some(label) = &self.label {
            let text = label.get(ctx);
            if !text.is_empty() {
                group = group.aria("label", text);
            }
        }
        if let Some(style) = style_attribute(span_declarations(&self.span, ctx)) {
            group = group.attr("style", style);
        }
        group
            .child(self.schema.get(ctx).render(ctx))
            .children(self.children.clone())
            .to_html()
            .style(layouts_style())
            .with_assets(&self.assets)
    }
}

impl Default for FusedGroup {
    fn default() -> Self {
        Self::make()
    }
}
