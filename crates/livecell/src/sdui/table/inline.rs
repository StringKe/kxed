//! 单元格与表头里的行内按钮：subtle 外观、compact 高度（tables.css 的 `kxed-table-inline-action`），有行内控件的行与没有的行同高。

use crate::sdui::schema::{Color, ElementKind, Variant};
use crate::sdui::{AttrBag, AttrBagExt};

pub(crate) const INLINE_ACTION: &str = "kxed-table-inline-action";

pub(crate) fn inline_button_attrs() -> AttrBag {
    AttrBag::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(Color::Default.class())
        .class(Variant::Ghost.class().unwrap_or_default())
        .class(INLINE_ACTION)
        .attr("type", "button")
}
