//! FusedGroup：把若干控件熔接成一个视觉整体，效果全部由 CSS 完成，服务端只给外壳一个 class。
//! 熔接把多个控件呈现为一个控件，屏幕阅读器需要一个 group 名字才说得清它们是一组，`label` 因此写成 `aria-label`，没有 label 时不写空属性。

use super::span::{layouts_style, span_declarations, style_attribute};
use crate::sdui::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, ColumnSpan, ElementKind, IntoClosure,
    IntoSchema, Schema, SchemaComponent, SchemaNode, SchemaSource,
};
use crate::sdui::{push_assets, push_style, Assets, Lazy, RenderSink, RenderSsr};

pub struct FusedGroup {
    label: Option<Closure<String>>,
    schema: SchemaSource,
    children: Vec<SchemaNode>,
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

    pub fn child(mut self, child: impl SchemaComponent) -> Self {
        self.children.push(SchemaNode::component(child));
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = SchemaNode>) -> Self {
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

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if !self.visible.get(ctx) {
            return;
        }
        let aria_label = self
            .label
            .as_ref()
            .map(|label| label.get(ctx))
            .filter(|text| !text.is_empty());
        let style = style_attribute(span_declarations(&self.span, ctx));
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            self.schema.get(ctx).render(ctx, s);
            for child in &self.children {
                child.render(ctx, s);
            }
        });
        crate::view! {
            <div
                class={ElementKind::FUSED_GROUP.default_classes()}
                role="group"
                aria-label=aria_label
                style=style
            >{body}</div>
        }
        .render_to(sink);
        push_style(sink, layouts_style());
        push_assets(sink, &self.assets);
    }
}

impl Default for FusedGroup {
    fn default() -> Self {
        Self::make()
    }
}
