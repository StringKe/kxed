//! Badge：独立展示型徽标。纯展示，不取数、不响应事件；颜色统一走 `Color` 语义色，外观由 `data-variant` 与 `data-kxed-size` 驱动样式表。

use super::display_style;
use crate::sdui::schema::{Closure, ClosureCtx, Color, IntoClosure, SchemaComponent, Size};
use crate::sdui::{push_style, RenderSink, RenderSsr, RenderSsrExt};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BadgeVariant {
    Filled,
    #[default]
    Light,
    Outline,
    /// 药丸退化成纯文字加一个圆点。
    Dot,
}

impl BadgeVariant {
    const fn token(self) -> &'static str {
        match self {
            Self::Filled => "filled",
            Self::Light => "light",
            Self::Outline => "outline",
            Self::Dot => "dot",
        }
    }
}

pub struct Badge {
    content: Closure<String>,
    color: Closure<Color>,
    variant: BadgeVariant,
    size: Closure<Size>,
}

impl Badge {
    pub fn make(content: impl IntoClosure<String>) -> Self {
        Self {
            content: content.into_closure(),
            color: Closure::value(Color::Primary),
            variant: BadgeVariant::default(),
            size: Closure::value(Size::Md),
        }
    }

    pub fn color(mut self, color: impl IntoClosure<Color>) -> Self {
        self.color = color.into_closure();
        self
    }

    pub fn variant(mut self, variant: BadgeVariant) -> Self {
        self.variant = variant;
        self
    }

    /// `variant(BadgeVariant::Dot)` 的简写。
    pub fn dot(mut self) -> Self {
        self.variant = BadgeVariant::Dot;
        self
    }

    pub fn size(mut self, size: impl IntoClosure<Size>) -> Self {
        self.size = size.into_closure();
        self
    }

    pub fn render(&self, sink: &mut RenderSink<'_>) {
        self.render_schema(&ClosureCtx::empty(), sink);
    }

    pub fn render_to_string(&self) -> String {
        RenderSsrExt::render_to_string(self)
    }
}

impl RenderSsr for Badge {
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        self.render_schema(&ClosureCtx::empty(), sink);
    }
}

impl SchemaComponent for Badge {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let color = self.color.get(ctx);
        sink.buf.push_static("<span class=\"kxed-badge ");
        sink.buf.push_attr_escaped(color.class());
        sink.buf.push_static("\" data-variant=\"");
        sink.buf.push_static(self.variant.token());
        sink.buf.push_static("\"");
        if let Some(size) = self.size.get(ctx).data_value() {
            sink.buf.push_static(" data-kxed-size=\"");
            sink.buf.push_attr_escaped(size);
            sink.buf.push_static("\"");
        }
        sink.buf.push_static(">");
        if self.variant == BadgeVariant::Dot {
            sink.buf
                .push_static("<span class=\"kxed-badge-dot\" aria-hidden=\"true\"></span>");
        }
        sink.buf.push_escaped(&self.content.get(ctx));
        sink.buf.push_static("</span>");
        push_style(sink, display_style());
    }
}
