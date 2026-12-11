//! 表体的四种非数据状态：加载骨架、空、错误与无权限，各自带 `data-state`，产品样式与测试都按它区分。
//! 错误独占一行，临时取数失败时可与保留的快照同时展示；alert 放在单元格内部，td 保持 cell 角色，表格导航的行列计数才不乱。

use super::{hooks, Frame};
use crate::hooks::TableHook;
use crate::sdui::schema::ElementKind;
use crate::sdui::{Button, Html, HtmlA, HtmlDiv, HtmlP, HtmlSpan, HtmlTd, HtmlTr, ToHtml};

/// 临时失败带重试按钮，按原查询重新取数；永久失败（坏游标、非法筛选）重试只会得到同样结果，只留文案。
pub(super) fn error(frame: &Frame<'_>, message: &str, retryable: bool) -> Html {
    let mut cell = HtmlTd::new()
        .class(ElementKind::TABLE_ERROR.default_classes())
        .colspan(frame.span())
        .child(HtmlDiv::new().role("alert").child(Html::text(message)));
    if retryable {
        let retry = Button::make(frame.ctx.sdui("sdui-retry")).action(frame.state.reload_action());
        cell = cell.child(
            HtmlDiv::new()
                .class(ElementKind::TABLE_STATE_ACTIONS.default_classes())
                .child(retry.render_with_context(&frame.ctx)),
        );
    }
    line(cell, "error")
}

/// 无权限与空态分开渲染：用户看到的是「无权查看」而不是「没有记录」，不出现空态动作，只有 `forbidden_actions` 给的出路。
pub(super) fn forbidden(frame: &Frame<'_>, message: &str) -> Html {
    let mut cell = HtmlTd::new()
        .class(ElementKind::TABLE_FORBIDDEN.default_classes())
        .colspan(frame.span())
        .child(
            HtmlP::new()
                .class(ElementKind::LABEL.default_classes())
                .child(Html::text(
                    &frame.table.view.forbidden_heading.get(&frame.ctx),
                )),
        );
    if !message.is_empty() {
        cell = cell.child(
            HtmlP::new()
                .class(ElementKind::TABLE_DESCRIPTION.default_classes())
                .child(Html::text(message)),
        );
    }
    if let Some(actions) = &frame.table.empty.forbidden_actions {
        cell = cell.child(
            HtmlDiv::new()
                .class(ElementKind::TABLE_STATE_ACTIONS.default_classes())
                .child(actions.get(&frame.ctx).render(&frame.ctx)),
        );
    }
    line(cell, "forbidden")
}

/// 首屏尚未取回数据时的骨架行。骨架对辅助技术隐藏，只在第一行留一句可读的加载提示。
pub(super) fn skeleton(frame: &Frame<'_>) -> Vec<Html> {
    let label = frame.table.view.loading_label.get(&frame.ctx);
    (0..frame.table.view.skeleton_rows)
        .map(|index| {
            let mut row = HtmlTr::new()
                .class(ElementKind::TABLE_ROW.default_classes())
                .class(ElementKind::TABLE_SKELETON.default_classes())
                .data("state", "loading");
            if index == 0 {
                row = row.aria("busy", "true");
            }
            for column in 0..frame.span() {
                let mut cell = HtmlTd::new().class(ElementKind::TABLE_CELL.default_classes());
                if index == 0 && column == 0 {
                    cell = cell.child(
                        HtmlSpan::new()
                            .class("kxed-sr-only")
                            .role("status")
                            .child(Html::text(&label)),
                    );
                }
                row = row.child(cell.child(HtmlSpan::new().aria("hidden", "true")));
            }
            row.to_html()
        })
        .collect()
}

pub(super) fn render(frame: &Frame<'_>) -> Html {
    let empty = &frame.table.empty;
    let mut cell = HtmlTd::new()
        .class(ElementKind::TABLE_EMPTY.default_classes())
        .colspan(frame.span());
    let rendered_actions = empty
        .actions
        .as_ref()
        .map(|actions| actions.get(&frame.ctx).render(&frame.ctx));
    if hooks::has_active_filters(frame.state) {
        let reset_url = frame.state.clear_all_filters_url();
        let has_custom_reset = rendered_actions
            .as_ref()
            .is_some_and(|actions| contains_reset_href(actions.__rendered(), &reset_url));
        if !has_custom_reset {
            let reset = HtmlA::new()
                .class(ElementKind::BUTTON.default_classes())
                .class("kxed-color-default")
                .href(reset_url)
                .data("livecell-navigate", "")
                .child(Html::text(&frame.ctx.sdui("sdui-table-reset-filters")));
            cell = cell
                .child(
                    HtmlDiv::new()
                        .class("kxed-empty-icon")
                        .aria("hidden", "true")
                        .child(crate::sdui::icons::search()),
                )
                .child(
                    HtmlP::new()
                        .class(ElementKind::LABEL.default_classes())
                        .child(Html::text(&frame.ctx.sdui("sdui-no-matching-results"))),
                );
            if let Some(before) = hooks::render(frame, TableHook::EmptyStateActionsBefore) {
                cell = cell.child(before);
            }
            cell = cell.child(
                HtmlDiv::new()
                    .class(ElementKind::TABLE_STATE_ACTIONS.default_classes())
                    .child(reset),
            );
            return line(cell, "empty");
        }
    }
    let icon = empty
        .icon
        .as_ref()
        .map_or_else(crate::sdui::feedback::empty::tray, |icon| {
            icon.get(&frame.ctx)
        });
    cell = cell.child(
        HtmlDiv::new()
            .class("kxed-empty-icon")
            .aria("hidden", "true")
            .child(icon),
    );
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
    if let Some(before) = hooks::render(frame, TableHook::EmptyStateActionsBefore) {
        cell = cell.child(before);
    }
    if let Some(actions) = rendered_actions {
        cell = cell.child(
            HtmlDiv::new()
                .class(ElementKind::TABLE_STATE_ACTIONS.default_classes())
                .child(actions),
        );
    }
    line(cell, "empty")
}

fn contains_reset_href(actions_html: &str, reset_url: &str) -> bool {
    if reset_url.is_empty() {
        return false;
    }
    let probe = HtmlA::new().href(reset_url).to_html().into_string();
    let Some(href_attr) = probe
        .strip_prefix("<a ")
        .and_then(|rest| rest.strip_suffix("></a>"))
    else {
        return false;
    };
    !href_attr.is_empty() && actions_html.contains(href_attr)
}

fn line(cell: HtmlTd, state: &str) -> Html {
    HtmlTr::new()
        .class(ElementKind::TABLE_ROW.default_classes())
        .data("state", state)
        .child(cell)
        .to_html()
}
