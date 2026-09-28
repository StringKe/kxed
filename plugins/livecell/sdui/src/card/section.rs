//! `CardSection`：Mantine `Card.Section` 的等价物。默认用负外边距抵消 `Card` 正文的内边距，
//! 贴满卡片宽度，`inherit_padding` 保留内边距，`bordered` 在上下加分隔线。

use super::card_style;
use crate::schema::{ClosureCtx, ElementKind, IntoSchema, Schema, SchemaComponent, SchemaSource};
use crate::{Html, HtmlDiv, ToHtml};

const CARD_SECTION: ElementKind = ElementKind::new("kxed-card-section");
const CARD_SECTION_BORDERED: ElementKind = ElementKind::new("kxed-card-section-bordered");
const CARD_SECTION_INSET: ElementKind = ElementKind::new("kxed-card-section-inset");

pub struct CardSection {
    schema: SchemaSource,
    children: Vec<Html>,
    bordered: bool,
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
            bordered: false,
            inherit_padding: false,
        }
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

    /// 上下加一条分隔线，用于把分区与正文其余部分隔开。
    pub fn bordered(mut self) -> Self {
        self.bordered = true;
        self
    }

    /// 保留卡片正文的内边距，不贴满卡片宽度。
    pub fn inherit_padding(mut self) -> Self {
        self.inherit_padding = true;
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let mut section = HtmlDiv::new().class(CARD_SECTION.default_classes());
        if self.bordered {
            section = section.class(CARD_SECTION_BORDERED.default_classes());
        }
        if self.inherit_padding {
            section = section.class(CARD_SECTION_INSET.default_classes());
        }
        section
            .child(self.schema.get(ctx).render(ctx))
            .children(self.children.clone())
            .to_html()
            .style(card_style())
    }
}

impl SchemaComponent for CardSection {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        self.render_with_context(context)
    }
}
