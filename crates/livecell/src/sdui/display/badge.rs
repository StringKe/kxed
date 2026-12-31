//! Badge：独立展示型徽标，默认 md 档。纯展示，不取数、不响应事件；颜色统一走 `Color` 语义色，外观由 `data-variant` 与 `data-kxed-size` 驱动样式表。

use super::display_style;
use crate::sdui::schema::{Closure, ClosureCtx, Color, IntoClosure, Size};
use crate::sdui::{RenderSsr, stylesheet, view};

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
    pulse: Closure<bool>,
}

impl Badge {
    pub fn make(content: impl IntoClosure<String>) -> Self {
        Self {
            content: content.into_closure(),
            color: Closure::value(Color::Primary),
            variant: BadgeVariant::default(),
            size: Closure::value(Size::Md),
            pulse: Closure::value(false),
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

    /// 开启呼吸点微指示，渲染时自动带 dot 态并附带 `.kxed-badge-pulse` 呼吸动画。
    pub fn pulse(self) -> Self {
        self.pulse_if(true)
    }

    pub fn pulse_if(mut self, pulse: impl IntoClosure<bool>) -> Self {
        self.pulse = pulse.into_closure();
        self
    }

    pub fn size(mut self, size: impl IntoClosure<Size>) -> Self {
        self.size = size.into_closure();
        self
    }

    /// 这条记录上算出的文字是否为空；空徽标由调用方决定不画。
    pub(crate) fn is_blank(&self, ctx: &ClosureCtx<'_>) -> bool {
        self.content.get(ctx).trim().is_empty()
    }

    pub(super) fn view<'a>(&'a self, ctx: &'a ClosureCtx<'_>) -> impl RenderSsr + 'a {
        let color = self.color.get(ctx);
        let pulse = self.pulse.get(ctx);
        let class = if pulse {
            format!("kxed-badge {} kxed-badge-pulse", color.class())
        } else {
            format!("kxed-badge {}", color.class())
        };
        let effective_variant = if pulse {
            BadgeVariant::Dot
        } else {
            self.variant
        };
        let variant = effective_variant.token();
        // 各档都写属性：样式表里不带属性的徽章取默认档 md，与通用 `Size::data_value` 的 sm 默认不同。
        let size = self.size.get(ctx).regular().name();
        let is_dot = effective_variant == BadgeVariant::Dot;
        let content = self.content.get(ctx);
        let body = view! {
            <span class={&class} data-variant={variant} data-kxed-size={size}>
                @if is_dot {
                    <span class="kxed-badge-dot" aria-hidden="true"></span>
                }
                {&content}
            </span>
        };
        (body, stylesheet(display_style()))
    }
}
