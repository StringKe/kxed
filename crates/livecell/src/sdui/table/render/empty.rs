//! 表体的四种非数据状态：加载骨架、空、错误与无权限，各自带 `data-state`，产品样式与测试都按它区分。
//! 错误独占一行，临时取数失败时可与保留的快照同时展示；alert 放在单元格内部，td 保持 cell 角色，表格导航的行列计数才不乱。

use super::{hooks, Frame};
use crate::hooks::TableHook;
use crate::sdui::schema::ElementKind;
use crate::sdui::{
    escape_attr_into, is_safe_url, render_with_assets, AttrBag, AttrBagExt, Button, RenderSink,
    RenderSsr,
};

/// 临时失败带重试按钮，按原查询重新取数；永久失败（坏游标、非法筛选）重试只会得到同样结果，只留文案。
pub(super) fn error(frame: &Frame<'_>, message: &str, retryable: bool, sink: &mut RenderSink<'_>) {
    line("error", sink, |s| {
        s.buf.push_static("<td class=\"");
        s.buf
            .push_attr_escaped(ElementKind::TABLE_ERROR.default_classes());
        s.buf.push_static("\" colspan=\"");
        s.buf.push_u64(u64::from(frame.span()));
        s.buf.push_static("\"><div role=\"alert\">");
        s.buf.push_escaped(message);
        s.buf.push_static("</div>");
        if retryable {
            let retry =
                Button::make(frame.ctx.sdui("sdui-retry")).action(frame.state.reload_action());
            s.buf.push_static("<div class=\"");
            s.buf
                .push_attr_escaped(ElementKind::TABLE_STATE_ACTIONS.default_classes());
            s.buf.push_static("\">");
            retry.render_with_context(&frame.ctx, s);
            s.buf.push_static("</div>");
        }
        s.buf.push_static("</td>");
    });
}

/// 无权限与空态分开渲染：用户看到的是「无权查看」而不是「没有记录」，不出现空态动作，只有 `forbidden_actions` 给的出路。
pub(super) fn forbidden(frame: &Frame<'_>, message: &str, sink: &mut RenderSink<'_>) {
    line("forbidden", sink, |s| {
        s.buf.push_static("<td class=\"");
        s.buf
            .push_attr_escaped(ElementKind::TABLE_FORBIDDEN.default_classes());
        s.buf.push_static("\" colspan=\"");
        s.buf.push_u64(u64::from(frame.span()));
        s.buf.push_static("\"><p class=\"");
        s.buf
            .push_attr_escaped(ElementKind::LABEL.default_classes());
        s.buf.push_static("\">");
        s.buf
            .push_escaped(&frame.table.view.forbidden_heading.get(&frame.ctx));
        s.buf.push_static("</p>");
        if !message.is_empty() {
            s.buf.push_static("<p class=\"");
            s.buf
                .push_attr_escaped(ElementKind::TABLE_DESCRIPTION.default_classes());
            s.buf.push_static("\">");
            s.buf.push_escaped(message);
            s.buf.push_static("</p>");
        }
        if let Some(actions) = &frame.table.empty.forbidden_actions {
            s.buf.push_static("<div class=\"");
            s.buf
                .push_attr_escaped(ElementKind::TABLE_STATE_ACTIONS.default_classes());
            s.buf.push_static("\">");
            actions.get(&frame.ctx).render(&frame.ctx, s);
            s.buf.push_static("</div>");
        }
        s.buf.push_static("</td>");
    });
}

/// 首屏尚未取回数据时的骨架行。骨架对辅助技术隐藏，只在第一行留一句可读的加载提示。
pub(super) fn skeleton(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    let label = frame.table.view.loading_label.get(&frame.ctx);
    for index in 0..frame.table.view.skeleton_rows {
        let mut tr_attrs = AttrBag::new()
            .class(ElementKind::TABLE_ROW.default_classes())
            .class(ElementKind::TABLE_SKELETON.default_classes())
            .data("state", "loading");
        if index == 0 {
            tr_attrs = tr_attrs.aria("busy", "true");
        }
        sink.buf.push_static("<tr");
        tr_attrs.write_to(sink.buf);
        sink.buf.push_static(">");
        for column in 0..frame.span() {
            sink.buf.push_static("<td class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::TABLE_CELL.default_classes());
            sink.buf.push_static("\">");
            if index == 0 && column == 0 {
                sink.buf
                    .push_static("<span class=\"kxed-sr-only\" role=\"status\">");
                sink.buf.push_escaped(&label);
                sink.buf.push_static("</span>");
            }
            sink.buf.push_static("<span aria-hidden=\"true\"></span></td>");
        }
        sink.buf.push_static("</tr>");
    }
}

pub(super) fn render(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    let empty = &frame.table.empty;
    let rendered_actions = empty
        .actions
        .as_ref()
        .map(|actions| render_with_assets(|s| actions.get(&frame.ctx).render(&frame.ctx, s)));
    line("empty", sink, |s| {
        s.buf.push_static("<td class=\"");
        s.buf
            .push_attr_escaped(ElementKind::TABLE_EMPTY.default_classes());
        s.buf.push_static("\" colspan=\"");
        s.buf.push_u64(u64::from(frame.span()));
        s.buf.push_static("\">");
        if hooks::has_active_filters(frame.state) {
            let reset_url = frame.state.clear_all_filters_url();
            let has_custom_reset = rendered_actions
                .as_ref()
                .is_some_and(|(html, _)| contains_reset_href(html, &reset_url));
            if !has_custom_reset {
                let reset_attrs = AttrBag::new()
                    .class(ElementKind::BUTTON.default_classes())
                    .class("kxed-color-default")
                    .attr("href", reset_url)
                    .data("livecell-navigate", "");
                s.buf
                    .push_static("<div class=\"kxed-empty-icon\" aria-hidden=\"true\">");
                crate::sdui::icons::search().render_to(s);
                s.buf.push_static("</div><p class=\"");
                s.buf
                    .push_attr_escaped(ElementKind::LABEL.default_classes());
                s.buf.push_static("\">");
                s.buf.push_escaped(&frame.ctx.sdui("sdui-no-matching-results"));
                s.buf.push_static("</p>");
                hooks::render(frame, TableHook::EmptyStateActionsBefore, s);
                s.buf.push_static("<div class=\"");
                s.buf
                    .push_attr_escaped(ElementKind::TABLE_STATE_ACTIONS.default_classes());
                s.buf.push_static("\"><a");
                reset_attrs.write_to(s.buf);
                s.buf.push_static(">");
                s.buf.push_escaped(&frame.ctx.sdui("sdui-table-reset-filters"));
                s.buf.push_static("</a></div></td>");
                return;
            }
        }
        let icon = empty
            .icon
            .as_ref()
            .map_or_else(crate::sdui::feedback::empty::tray, |icon| {
                icon.get(&frame.ctx)
            });
        s.buf
            .push_static("<div class=\"kxed-empty-icon\" aria-hidden=\"true\">");
        icon.render_to(s);
        s.buf.push_static("</div>");
        let heading = match &empty.heading {
            Some(heading) => heading.get(&frame.ctx),
            None => empty.message.get(&frame.ctx),
        };
        s.buf.push_static("<p class=\"");
        s.buf
            .push_attr_escaped(ElementKind::LABEL.default_classes());
        s.buf.push_static("\">");
        s.buf.push_escaped(&heading);
        s.buf.push_static("</p>");
        if let Some(description) = &empty.description {
            s.buf.push_static("<p class=\"");
            s.buf
                .push_attr_escaped(ElementKind::TABLE_DESCRIPTION.default_classes());
            s.buf.push_static("\">");
            s.buf.push_escaped(&description.get(&frame.ctx));
            s.buf.push_static("</p>");
        }
        hooks::render(frame, TableHook::EmptyStateActionsBefore, s);
        if let Some((actions_html, actions_assets)) = rendered_actions {
            s.assets.extend_assets(&actions_assets);
            s.buf.push_static("<div class=\"");
            s.buf
                .push_attr_escaped(ElementKind::TABLE_STATE_ACTIONS.default_classes());
            s.buf.push_static("\">");
            s.buf.push_raw(&actions_html);
            s.buf.push_static("</div>");
        }
        s.buf.push_static("</td>");
    });
}

fn contains_reset_href(actions_html: &str, reset_url: &str) -> bool {
    if reset_url.is_empty() || !is_safe_url(reset_url) {
        return false;
    }
    let mut probe = String::with_capacity(reset_url.len() + 7);
    probe.push_str("href=\"");
    escape_attr_into(&mut probe, reset_url);
    probe.push('"');
    actions_html.contains(&probe)
}

fn line(state: &str, sink: &mut RenderSink<'_>, body: impl FnOnce(&mut RenderSink<'_>)) {
    let tr_attrs = AttrBag::new()
        .class(ElementKind::TABLE_ROW.default_classes())
        .data("state", state);
    sink.buf.push_static("<tr");
    tr_attrs.write_to(sink.buf);
    sink.buf.push_static(">");
    body(sink);
    sink.buf.push_static("</tr>");
}
