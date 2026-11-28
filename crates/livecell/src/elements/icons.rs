//! CSS 画的图标：形状只由 class 决定，尺寸与描边读 tokens.css，不随字体里的字形、粗细与基线变化。

use super::{HtmlSpan, ToHtml};
use crate::Html;

/// 关闭与移除键里的叉号。按钮自己带 `aria-label`，叉号对读屏隐藏。
pub fn close_icon() -> Html {
    HtmlSpan::new()
        .class("kxed-close-icon")
        .aria("hidden", "true")
        .to_html()
}
