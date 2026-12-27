//! `CardSection`：贴满卡片宽度的分区。用负外边距抵消 `Card` 正文的内边距，自身不带内边距；`inherit_padding` 补回卡片的左右内边距，`divided` 在上下加分隔线。

use super::card_style;
use crate::sdui::schema::{
    ClosureCtx, ElementKind, IntoSchema, Schema, SchemaComponent, SchemaComponentExt, SchemaNode,
    SchemaSource,
};
use crate::sdui::{AttrBag, AttrBagExt, RenderSsr, stylesheet};

const CARD_SECTION: ElementKind = ElementKind::new("kxed-card-section");
const CARD_SECTION_DIVIDED: ElementKind = ElementKind::new("kxed-card-section-divided");
const CARD_SECTION_PADDED: ElementKind = ElementKind::new("kxed-card-section-padded");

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

    /// 分区仍贴满卡片宽度，内容按卡片的左右内边距缩进。
    pub fn inherit_padding(mut self) -> Self {
        self.inherit_padding = true;
        self
    }

    fn view<'a>(&'a self, ctx: &'a ClosureCtx<'_>) -> impl RenderSsr + 'a {
        let mut attrs = AttrBag::new().class(CARD_SECTION.default_classes());
        if self.divided {
            attrs = attrs.class(CARD_SECTION_DIVIDED.default_classes());
        }
        if self.inherit_padding {
            attrs = attrs.class(CARD_SECTION_PADDED.default_classes());
        }

        let body = crate::view! {
            <div ..attrs>
                {self.schema.view_in(ctx)}
                @for child in &self.children {
                    {child.view_in(ctx)}
                }
            </div>
        };
        (body, stylesheet(card_style()))
    }
}

crate::sdui::schema::impl_schema_render!(view CardSection);
