//! 空态与错误态。两者都是一条铺满整行的 `<tr>`，取数失败时上一页记录仍在，
//! 表格显示旧数据加一条错误，而不是一张空表。

use super::Frame;
use crate::schema::ElementKind;
use crate::{Html, HtmlDiv, HtmlP, HtmlTd, HtmlTr, ToHtml};

pub(super) fn error(frame: &Frame<'_>, message: &str) -> Html {
    let cell = HtmlTd::new()
        .class(ElementKind::TABLE_ERROR.default_classes())
        .colspan(frame.span())
        .role("alert")
        .child(Html::text(message));
    line(cell)
}

pub(super) fn render(frame: &Frame<'_>) -> Html {
    let empty = &frame.table.empty;
    let mut cell = HtmlTd::new()
        .class(ElementKind::TABLE_EMPTY.default_classes())
        .colspan(frame.span());
    if !empty.is_rich() {
        return line(cell.child(Html::text(&empty.message.get(&frame.ctx))));
    }
    if let Some(icon) = &empty.icon {
        cell = cell.child(
            HtmlDiv::new()
                .aria("hidden", "true")
                .child(icon.get(&frame.ctx)),
        );
    }
    let heading = match &empty.heading {
        Some(heading) => heading.get(&frame.ctx),
        None => empty.message.get(&frame.ctx),
    };
    cell = cell.child(
        HtmlP::new()
            .class(ElementKind::LABEL.default_classes())
            .child(Html::text(&heading)),
    );
    if let Some(description) = &empty.description {
        cell = cell.child(
            HtmlP::new()
                .class(ElementKind::TABLE_DESCRIPTION.default_classes())
                .child(Html::text(&description.get(&frame.ctx))),
        );
    }
    if let Some(actions) = &empty.actions {
        cell = cell.child(
            HtmlDiv::new()
                .class(ElementKind::TABLE_ROW_ACTIONS.default_classes())
                .child(actions.get(&frame.ctx).render(&frame.ctx)),
        );
    }
    line(cell)
}

fn line(cell: HtmlTd) -> Html {
    HtmlTr::new()
        .class(ElementKind::TABLE_ROW.default_classes())
        .child(cell)
        .to_html()
}
