//! FusedGroup：把若干控件熔接成一个视觉整体，效果全部由 CSS 完成，服务端只给外壳一个 class。
//! 熔接把多个控件呈现为一个控件，屏幕阅读器需要一个 group 名字才说得清它们是一组，`label` 因此写成 `aria-label`，没有 label 时不写空属性。

use super::builders::{layout_children_builders, layout_visibility_builders};
use super::span::{layouts_style, render_children, span_declarations, style_attribute};
use crate::sdui::schema::nested::collecting_hidden;
use crate::sdui::schema::{
    field_api::component_asset_builders, shape, Closure, ClosureCtx, ColumnSpan, ElementKind,
    IntoClosure, IntoSchema, Schema, SchemaNode, SchemaSource,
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

    layout_children_builders!();
    layout_visibility_builders!();

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if !self.visible.get(ctx) {
            if collecting_hidden(ctx) {
                render_children(&self.schema, &self.children, ctx, sink);
            }
            return;
        }
        // 几个控件熔接成一行，占位也只画一个输入框。
        shape::leaf(ctx, shape::Leaf::Input, &self.span);
        let ctx = &ctx.shaped_if(false);
        let aria_label = self
            .label
            .as_ref()
            .map(|label| label.get(ctx))
            .filter(|text| !text.is_empty());
        let style = style_attribute(span_declarations(&self.span, ctx));
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            render_children(&self.schema, &self.children, ctx, s);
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
