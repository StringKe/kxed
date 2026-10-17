//! Badge：独立展示型徽标，对标 Mantine Badge，颜色语义遵循 Ant Design。纯展示，不取数、
//! 不响应事件；颜色统一走 `Color` 语义色，外观由 `data-variant` 与 `data-kxed-size` 驱动样式表。

use super::display_style;
use crate::schema::{Closure, ClosureCtx, Color, IntoClosure, SchemaComponent, Size};
use crate::{Html, HtmlSpan, ToHtml};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BadgeVariant {
    Filled,
    #[default]
    Light,
    Outline,
    /// 药丸退化成纯文字加一个圆点，对标 Ant `Badge status` 的点状徽标。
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

    pub fn render(&self) -> Html {
        self.render_schema(&ClosureCtx::empty())
    }
}

impl SchemaComponent for Badge {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        let color = self.color.get(context);
        let mut badge = HtmlSpan::new()
            .class("kxed-badge")
            .class(color.class())
            .data("variant", self.variant.token());
        if let Some(size) = self.size.get(context).data_value() {
            badge = badge.data("kxed-size", size);
        }
        if self.variant == BadgeVariant::Dot {
            badge = badge.child(
                HtmlSpan::new()
                    .class("kxed-badge-dot")
                    .aria("hidden", "true")
                    .to_html(),
            );
        }
        badge
            .child(Html::text(&self.content.get(context)))
            .to_html()
            .style(display_style())
    }
}
