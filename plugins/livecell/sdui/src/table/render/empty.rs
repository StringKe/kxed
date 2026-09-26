//! 错误独占一行，临时取数失败时可与保留的快照同时展示。
//! alert 放在单元格内部，td 保持 cell 角色，表格导航的行列计数才不乱。

use super::Frame;
use crate::schema::ElementKind;
use crate::{Html, HtmlDiv, HtmlP, HtmlTd, HtmlTr, ToHtml};

pub(super) fn error(frame: &Frame<'_>, message: &str) -> Html {
    let cell = HtmlTd::new()
        .class(ElementKind::TABLE_ERROR.default_classes())
        .colspan(frame.span())
        .child(HtmlDiv::new().role("alert").child(Html::text(message)));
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
