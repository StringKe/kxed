//! `CardSection`：贴满卡片宽度的分区。用负外边距抵消 `Card` 正文的内边距，自身不带内边距；`inherit_padding` 补回卡片的左右内边距，`divided` 在上下加分隔线。

use super::{
    card_condition_builders, card_style, card_visibility_builders, effective_condition,
    render_children, style_attribute,
};
use crate::sdui::layouts::GridColumns;
use crate::sdui::schema::nested::collecting_hidden;
use crate::sdui::schema::{
    Closure, ClosureCtx, ColumnSpan, Condition, ElementKind, IntoSchema, Schema, SchemaComponent,
    SchemaNode, SchemaSource, field_api::component_asset_builders, shape,
};
use crate::sdui::{
    Assets, AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr, push_assets, push_style,
};

const CARD_SECTION: ElementKind = ElementKind::new("kxed-card-section");
const CARD_SECTION_DIVIDED: ElementKind = ElementKind::new("kxed-card-section-divided");
const CARD_SECTION_PADDED: ElementKind = ElementKind::new("kxed-card-section-padded");

pub struct CardSection {
    schema: SchemaSource,
    children: Vec<SchemaNode>,
    divided: bool,
    inherit_padding: bool,
    visible: Closure<bool>,
    visible_when: Option<Condition>,
    columns: GridColumns,
    span: ColumnSpan,
    assets: Assets,
}

impl Default for CardSection {
    fn default() -> Self {
        Self::make()
    }
}

impl CardSection {
    pub fn make() -> Self {
        Self {
            schema: Schema::new().into_schema(),
            children: Vec::new(),
            divided: false,
            inherit_padding: false,
            visible: Closure::value(true),
            visible_when: None,
            columns: GridColumns::default(),
            span: ColumnSpan::default(),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);
    crate::sdui::layouts::layout_span_builders!(span);
    crate::sdui::layouts::layout_columns_builders!(columns);
    card_visibility_builders!();
    card_condition_builders!();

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

    /// 上下加一条分隔线，用于把分区与正文其余部分隔开。
    pub fn divided(mut self) -> Self {
        self.divided = true;
        self
    }

    /// 分区仍贴满卡片宽度，内容按卡片的左右内边距缩进。
    pub fn inherit_padding(mut self) -> Self {
        self.inherit_padding = true;
        self
    }

    fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let cond = effective_condition(ctx, self.visible_when.as_ref());
        let child_ctx = cond.as_ref().map(|c| ctx.with_condition(c)).unwrap_or(*ctx);
        if !self.visible.get(ctx) {
            if collecting_hidden(ctx) {
                render_children(&self.schema, &self.children, &child_ctx, sink);
            }
            return;
        }
        let _shape = shape::open(&child_ctx, shape::Block::Grid, &self.columns, &self.span);
        let mut attrs = AttrBag::new().class(CARD_SECTION.default_classes());
        if self.divided {
            attrs = attrs.class(CARD_SECTION_DIVIDED.default_classes());
        }
        if self.inherit_padding {
            attrs = attrs.class(CARD_SECTION_PADDED.default_classes());
        }
        let mut declarations = self.columns.declarations(&child_ctx);
        if !declarations.is_empty() {
            attrs = attrs.class(ElementKind::GRID.default_classes());
        }
        declarations.extend(self.span.style(&child_ctx));
        if let Some(condition) = &self.visible_when {
            attrs = attrs
                .attr("x-data", "{}")
                .attr("x-show", condition.expression(ctx));
            if !condition.matches_for_x_show(ctx) {
                declarations.push("display:none".to_string());
            }
        }
        if let Some(style) = style_attribute(declarations) {
            attrs = attrs.attr("style", style);
        }
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            render_children(&self.schema, &self.children, &child_ctx, s);
        });
        crate::view! {
            <div ..attrs>{body}</div>
        }
        .render_to(sink);
        push_style(sink, card_style());
        push_assets(sink, &self.assets);
    }
}

crate::sdui::schema::impl_schema_render!(CardSection);
