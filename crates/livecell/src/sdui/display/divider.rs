//! Divider：水平或垂直分隔线，可选带标签。纯展示；垂直分隔线不支持标签。

use super::display_style;
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, SchemaComponent};
use crate::sdui::{push_style, RenderSink, RenderSsr, RenderSsrExt};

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

    pub fn render(&self, sink: &mut RenderSink<'_>) {
        self.render_schema(&ClosureCtx::empty(), sink);
    }

    pub fn render_to_string(&self) -> String {
        RenderSsrExt::render_to_string(self)
    }
}

impl RenderSsr for Divider {
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        self.render_schema(&ClosureCtx::empty(), sink);
    }
}

impl SchemaComponent for Divider {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if self.orientation == DividerOrientation::Vertical {
            sink.buf.push_static(
                "<div class=\"kxed-divider kxed-divider-vertical\" role=\"separator\" aria-orientation=\"vertical\"></div>",
            );
            push_style(sink, display_style());
            return;
        }
        let Some(label) = &self.label else {
            sink.buf.push_static("<hr class=\"kxed-divider\">");
            push_style(sink, display_style());
            return;
        };
        sink.buf
            .push_static("<div class=\"kxed-divider kxed-divider-labelled\" data-label-position=\"");
        sink.buf.push_static(self.label_position.token());
        sink.buf.push_static(
            "\" role=\"separator\" aria-orientation=\"horizontal\"><span class=\"kxed-divider-line\" aria-hidden=\"true\"></span><span class=\"kxed-divider-text\">",
        );
        sink.buf.push_escaped(&label.get(ctx));
        sink.buf.push_static(
            "</span><span class=\"kxed-divider-line\" aria-hidden=\"true\"></span></div>",
        );
        push_style(sink, display_style());
    }
}
