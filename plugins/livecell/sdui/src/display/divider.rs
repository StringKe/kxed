//! Divider：水平或垂直分隔线，可选带标签，对标 Ant Divider 与 Mantine Divider。纯展示；
//! 垂直分隔线不支持标签，与 Ant Design 一致。

use super::display_style;
use crate::schema::{Closure, ClosureCtx, IntoClosure, SchemaComponent};
use crate::{Html, HtmlDiv, HtmlHr, HtmlSpan, ToHtml};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DividerOrientation {
    #[default]
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DividerLabelPosition {
    Left,
    #[default]
    Center,
    Right,
}

impl DividerLabelPosition {
    const fn token(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
        }
    }
}

pub struct Divider {
    orientation: DividerOrientation,
    label: Option<Closure<String>>,
    label_position: DividerLabelPosition,
}

impl Divider {
    pub fn make() -> Self {
        Self {
            orientation: DividerOrientation::default(),
            label: None,
            label_position: DividerLabelPosition::default(),
        }
    }

    pub fn vertical() -> Self {
        Self::make().orientation(DividerOrientation::Vertical)
    }

    pub fn orientation(mut self, orientation: DividerOrientation) -> Self {
        self.orientation = orientation;
        self
    }

    /// 垂直分隔线忽略标签，只有水平分隔线渲染它。
    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = Some(label.into_closure());
        self
    }

    pub fn label_position(mut self, position: DividerLabelPosition) -> Self {
        self.label_position = position;
        self
    }

    pub fn render(&self) -> Html {
        self.render_schema(&ClosureCtx::empty())
    }
}

impl SchemaComponent for Divider {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        if self.orientation == DividerOrientation::Vertical {
            return HtmlDiv::new()
                .class("kxed-divider")
                .class("kxed-divider-vertical")
                .role("separator")
                .aria("orientation", "vertical")
                .to_html()
                .style(display_style());
        }
        let Some(label) = &self.label else {
            return HtmlHr::new()
                .class("kxed-divider")
                .to_html()
                .style(display_style());
        };
        let line = || {
            HtmlSpan::new()
                .class("kxed-divider-line")
                .aria("hidden", "true")
                .to_html()
        };
        HtmlDiv::new()
            .class("kxed-divider")
            .class("kxed-divider-labelled")
            .data("label-position", self.label_position.token())
            .role("separator")
            .aria("orientation", "horizontal")
            .child(line())
            .child(
                HtmlSpan::new()
                    .class("kxed-divider-text")
                    .child(Html::text(&label.get(context)))
                    .to_html(),
            )
            .child(line())
            .to_html()
            .style(display_style())
    }
}
