//! Indicator：在子元素角落显示圆点或数字，默认主色。数字超过 `max` 显示 `<max>+`，取值为 0 时默认照常显示，`without_zero` 可以隐藏；纯展示，不取数、不轮询。

use super::display_style;
use crate::sdui::schema::{
    Closure, ClosureCtx, Color, IntoClosure, SchemaComponent, SchemaComponentExt, SchemaNode,
};
use crate::sdui::{RenderSsr, stylesheet, view};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IndicatorPosition {
    #[default]
    TopEnd,
    TopStart,
    BottomEnd,
    BottomStart,
}

impl IndicatorPosition {
    const fn token(self) -> &'static str {
        match self {
            Self::TopEnd => "top-end",
            Self::TopStart => "top-start",
            Self::BottomEnd => "bottom-end",
            Self::BottomStart => "bottom-start",
        }
    }
}

pub struct Indicator {
    content: SchemaNode,
    color: Closure<Color>,
    value: Option<Closure<u64>>,
    max: u64,
    show_zero: bool,
    position: IndicatorPosition,
    label: Option<Closure<String>>,
}

impl Indicator {
    /// 没有 `value` 时始终是不带文字的圆点。
    pub fn make(content: impl SchemaComponent) -> Self {
        Self {
            content: SchemaNode::component(content),
            color: Closure::value(Color::Primary),
            value: None,
            max: 99,
            show_zero: true,
            position: IndicatorPosition::default(),
            label: None,
        }
    }

    pub fn value(mut self, value: impl IntoClosure<u64>) -> Self {
        self.value = Some(value.into_closure());
        self
    }

    /// 数字上限，超过时显示 `<max>+`，默认 99。
    pub fn max(mut self, max: u64) -> Self {
        self.max = max;
        self
    }

    pub fn color(mut self, color: impl IntoClosure<Color>) -> Self {
        self.color = color.into_closure();
        self
    }

    pub fn position(mut self, position: IndicatorPosition) -> Self {
        self.position = position;
        self
    }

    /// 取值为 0 时不画角标，默认显示 0。
    pub fn without_zero(mut self) -> Self {
        self.show_zero = false;
        self
    }

    /// 供屏幕阅读器使用的说明文字，视觉上隐藏。
    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = Some(label.into_closure());
        self
    }

    pub(super) fn view<'a>(&'a self, ctx: &'a ClosureCtx<'_>) -> impl RenderSsr + 'a {
        let count = self.value.as_ref().map(|value| value.get(ctx));
        let visible = !matches!(count, Some(0)) || self.show_zero;
        let badge = visible.then(|| {
            let text = count.map(|count| {
                if count > self.max {
                    format!("{}+", self.max)
                } else {
                    count.to_string()
                }
            });
            let color = self.color.get(ctx);
            let class = if text.is_none() {
                format!("kxed-indicator-badge {} kxed-indicator-dot", color.class())
            } else {
                format!("kxed-indicator-badge {}", color.class())
            };
            let label = self.label.as_ref().map(|label| label.get(ctx));
            // 纯圆点或已提供显式无障碍 label 时屏蔽角标节点，有数字无 label 时保留给读屏。
            let badge_hidden = text.is_none() || label.is_some();
            (class, text, label, badge_hidden)
        });
        let placement = self.position.token();
        let body = view! {
            <span class="kxed-indicator">
                {self.content.view_in(ctx)}
                @if let Some((class, text, label, badge_hidden)) = &badge {
                    <span
                        class={class}
                        data-placement={placement}
                        aria-hidden={badge_hidden.then_some("true")}
                    >
                        {text}
                    </span>
                    @if let Some(label) = label {
                        <span class="kxed-sr-only">{label}</span>
                    }
                }
            </span>
        };
        (body, stylesheet(display_style()))
    }
}
