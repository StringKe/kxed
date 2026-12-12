//! Indicator：在子元素角落显示圆点或数字。数字超过 `max` 显示 `<max>+`，取值为 0 时默认隐藏，`with_zero` 可以强制显示；纯展示，不取数、不轮询。

use super::display_style;
use crate::sdui::schema::{Closure, ClosureCtx, Color, IntoClosure, SchemaComponent, SchemaNode};
use crate::sdui::{push_style, view, Lazy, RenderSink, RenderSsr, RenderSsrExt};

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
            color: Closure::value(Color::Danger),
            value: None,
            max: 99,
            show_zero: false,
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

    /// 取值为 0 时仍然显示，默认隐藏。
    pub fn with_zero(mut self) -> Self {
        self.show_zero = true;
        self
    }

    /// 供屏幕阅读器使用的说明文字，视觉上隐藏。
    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = Some(label.into_closure());
        self
    }

    pub fn render(&self, sink: &mut RenderSink<'_>) {
        self.render_schema(&ClosureCtx::empty(), sink);
    }

    pub fn render_to_string(&self) -> String {
        RenderSsrExt::render_to_string(self)
    }
}

impl RenderSsr for Indicator {
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        self.render_schema(&ClosureCtx::empty(), sink);
    }
}

impl SchemaComponent for Indicator {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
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
            (class, text, label)
        });
        let placement = self.position.token();
        view! {
            <span class="kxed-indicator">
                {Lazy::new(|s| self.content.render(ctx, s))}
                @if let Some((class, text, label)) = &badge {
                    <span class={class} data-placement={placement} aria-hidden="true">
                        {text}
                    </span>
                    @if let Some(label) = label {
                        <span class="kxed-sr-only">{label}</span>
                    }
                }
            </span>
        }
        .render_to(sink);
        push_style(sink, display_style());
    }
}
