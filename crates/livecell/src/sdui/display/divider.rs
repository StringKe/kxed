//! Divider：水平或垂直分隔线，可选带标签。纯展示；垂直分隔线不支持标签。

use super::display_style;
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure};
use crate::sdui::{RenderSsr, stylesheet, view};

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

    pub(super) fn view<'a>(&'a self, ctx: &'a ClosureCtx<'_>) -> impl RenderSsr + 'a {
        let vertical = self.orientation == DividerOrientation::Vertical;
        let label = self
            .label
            .as_ref()
            .filter(|_| !vertical)
            .map(|label| label.get(ctx));
        let pos = self.label_position.token();
        let rule = (!vertical && label.is_none()).then(|| view! { <hr class="kxed-divider"> });
        let divider = vertical.then(|| view! {
            <div class="kxed-divider kxed-divider-vertical" role="separator" aria-orientation="vertical"></div>
        });
        let labelled = label.map(|text| view! {
            <div class="kxed-divider kxed-divider-labelled" data-label-position={pos} role="separator" aria-orientation="horizontal">
                <span class="kxed-divider-line" aria-hidden="true"></span>
                <span class="kxed-divider-text">{&text}</span>
                <span class="kxed-divider-line" aria-hidden="true"></span>
            </div>
        });
        (rule, divider, labelled, stylesheet(display_style()))
    }
}
