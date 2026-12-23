//! 单元格与表头里的行内按钮：与行动作同取 subtle、compact-xs 档，有行内控件的行与没有的行同高；`kxed-table-inline-action` 只供触屏外扩点击区。

use crate::sdui::schema::{Color, ElementKind, Size, Variant};
use crate::sdui::{AttrBag, AttrBagExt};

pub(crate) const INLINE_ACTION: &str = "kxed-table-inline-action";

/// 标题列空值占位的链接或按钮，点击区铺满整格。
pub(crate) const EMPTY_LINK: &str = "kxed-table-empty-link";

pub(crate) fn inline_button_attrs() -> AttrBag {
    Size::CompactXs
        .apply(AttrBag::new())
        .class(ElementKind::BUTTON.default_classes())
        .class(Color::Gray.class())
        .class(Variant::Subtle.class())
        .class(INLINE_ACTION)
        .attr("type", "button")
}
