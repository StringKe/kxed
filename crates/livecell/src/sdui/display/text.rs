//! TextBlock：排版文本，自定义页面用它取字号档、次要色与字重，不再写内联样式。

use super::display_style;
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, Size};
use crate::sdui::{RenderSsr, stylesheet, view};

/// 字重档，取值对应 `--kxed-font-weight-*` token。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextWeight {
    Regular,
    Medium,
    Bold,
}

impl TextWeight {
    pub(super) const fn token(self) -> &'static str {
        match self {
            Self::Regular => "regular",
            Self::Medium => "medium",
            Self::Bold => "bold",
        }
    }
}

/// 一段文本，默认渲染 `<p>`；文本经转义输出。
pub struct TextBlock {
    text: Closure<String>,
    size: Size,
    weight: Option<TextWeight>,
    dimmed: bool,
    span: bool,
    truncate: bool,
}

impl TextBlock {
    pub fn make(text: impl IntoClosure<String>) -> Self {
        Self {
            text: text.into_closure(),
            size: Size::Md,
            weight: None,
            dimmed: false,
            span: false,
            truncate: false,
        }
    }

    /// 字号档 `Xs` 到 `Xl`，默认 `Md`（1rem）。
    pub fn size(mut self, size: Size) -> Self {
        self.size = size.regular();
        self
    }

    pub fn weight(mut self, weight: TextWeight) -> Self {
        self.weight = Some(weight);
        self
    }

    /// 次要色。
    pub fn dimmed(mut self) -> Self {
        self.dimmed = true;
        self
    }

    /// 改成行内 `<span>`。
    pub fn span(mut self) -> Self {
        self.span = true;
        self
    }

    /// 单行溢出显示省略号。
    pub fn truncate(mut self) -> Self {
        self.truncate = true;
        self
    }

    pub(super) fn view<'a>(&'a self, ctx: &'a ClosureCtx<'_>) -> impl RenderSsr + 'a {
        let text = self.text.get(ctx);
        let size = self.size.name();
        let weight = self.weight.map(TextWeight::token);
        let dimmed = self.dimmed.then_some("");
        let truncate = self.truncate.then_some("");
        let span = self.span;
        let body = view! {
            @if span {
                <span class="kxed-text" data-kxed-size={size} data-kxed-weight={weight} data-kxed-dimmed={dimmed} data-kxed-truncate={truncate}>{&text}</span>
            } else {
                <p class="kxed-text" data-kxed-size={size} data-kxed-weight={weight} data-kxed-dimmed={dimmed} data-kxed-truncate={truncate}>{&text}</p>
            }
        };
        (body, stylesheet(display_style()))
    }
}
