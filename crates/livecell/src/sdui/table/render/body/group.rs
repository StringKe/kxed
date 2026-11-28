//! 分组标题行。它和数据行同处一个 `<tbody>`，组标题因此不打断表格的行列结构。

use super::Frame;
use crate::sdui::schema::ElementKind;
use crate::sdui::table::records::RecordGroup;
use crate::sdui::{Html, HtmlTh, HtmlTr, ToHtml};

pub(super) fn header(frame: &Frame<'_>, group: &RecordGroup) -> Html {
    HtmlTr::new()
        .class(ElementKind::TABLE_GROUP_HEADER.default_classes())
        .data("livecell-key", format!("group:{}", group.key()))
        .child(
            HtmlTh::new()
                .colspan(frame.span())
                .scope("colgroup")
                .child(Html::text(group.label())),
        )
        .to_html()
}
