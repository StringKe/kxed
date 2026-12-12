//! `CardSection`：贴满卡片宽度的分区。默认用负外边距抵消 `Card` 正文的内边距，贴满卡片宽度，`inherit_padding` 保留内边距，`divided` 在上下加分隔线。

use super::card_style;
use crate::sdui::schema::{
    ClosureCtx, ElementKind, IntoSchema, Schema, SchemaComponent, SchemaNode, SchemaSource,
};
use crate::sdui::{push_style, AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr};

const CARD_SECTION: ElementKind = ElementKind::new("kxed-card-section");
const CARD_SECTION_DIVIDED: ElementKind = ElementKind::new("kxed-card-section-divided");
const CARD_SECTION_INSET: ElementKind = ElementKind::new("kxed-card-section-inset");

pub struct CardSection {
    schema: SchemaSource,
    children: Vec<SchemaNode>,
    divided: bool,
    inherit_padding: bool,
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
        }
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

    /// 上下加一条分隔线，用于把分区与正文其余部分隔开。
    pub fn divided(mut self) -> Self {
        self.divided = true;
        self
    }

    /// 保留卡片正文的内边距，不贴满卡片宽度。
    pub fn inherit_padding(mut self) -> Self {
        self.inherit_padding = true;
        self
    }

    fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let mut attrs = AttrBag::new().class(CARD_SECTION.default_classes());
        if self.divided {
            attrs = attrs.class(CARD_SECTION_DIVIDED.default_classes());
        }
        if self.inherit_padding {
            attrs = attrs.class(CARD_SECTION_INSET.default_classes());
        }
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            self.schema.get(ctx).render(ctx, s);
            for child in &self.children {
                child.render(ctx, s);
            }
        });
        crate::view! {
            <div ..attrs>{body}</div>
        }
        .render_to(sink);
        push_style(sink, card_style());
    }
}

crate::sdui::schema::impl_schema_render!(CardSection);
