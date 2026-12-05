//! 内置关闭图标容器：尺寸由 `--kxed-close-icon-size` 决定，内联渲染统一 Lucide 叉号 SVG。

use super::{HtmlSpan, ToHtml};
#[cfg(not(feature = "sdui"))]
use crate::icons;
#[cfg(feature = "sdui")]
use crate::sdui::icons;
use crate::Html;

/// 关闭与移除键里的叉号。按钮自己带 `aria-label`，叉号对读屏隐藏。
pub fn close_icon() -> Html {
    HtmlSpan::new()
        .class("kxed-close-icon")
        .aria("hidden", "true")
        .child(icons::x())
        .to_html()
}
