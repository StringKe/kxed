//! 表体的四种非数据状态：加载骨架、空、错误与无权限，各自带 `data-state`，产品样式与测试都按它区分。
//! 错误独占一行，临时取数失败时可与保留的快照同时展示；alert 放在单元格内部，td 保持 cell 角色，表格导航的行列计数才不乱。

use super::{Frame, hooks};
use crate::hooks::TableHook;
use crate::sdui::schema::ElementKind;
use crate::sdui::{
    AttrBag, AttrBagExt, Button, RenderSink, escape_attr_into, is_safe_url, render_with_assets,
};

/// 临时失败带重试按钮，按原查询重新取数；永久失败（坏游标、非法筛选）重试只会得到同样结果，只留文案；
/// 筛选快照过期时附带重置筛选链接，避免用户停在死胡同。
pub(super) fn error(frame: &Frame<'_>, message: &str, retryable: bool, sink: &mut RenderSink<'_>) {
    let class = ElementKind::TABLE_ERROR.default_classes();
    let colspan = frame.span().to_string();
    let colspan_ref = colspan.as_str();
    let actions_class = ElementKind::TABLE_STATE_ACTIONS.default_classes();
    let show_reset = !retryable && frame.state.has_missing_filter_ref();
    line("error", sink, |s| {
        let retry_view = crate::Lazy::new(|inner: &mut RenderSink<'_>| {
            let retry = Button::make(frame.ctx.sdui("sdui-retry"))
                .variant_default()
                .action(frame.state.reload_action());
            retry.render_with_context(&frame.ctx, inner);
        });
        let retry_ref = &retry_view;
        let reset_view = crate::Lazy::new(|inner: &mut RenderSink<'_>| {
            let reset_attrs = AttrBag::new()
                .class(ElementKind::BUTTON.default_classes())
                .class(crate::sdui::schema::Variant::Default.class())
                .attr("href", frame.state.clear_all_filters_url())
                .data("livecell-navigate", "");
            let reset_text = frame.ctx.sdui("sdui-table-reset-filters");
            inner.render(crate::view! {
                <a ..&reset_attrs>{&reset_text}</a>
            });
        });
        let reset_ref = &reset_view;
        s.render(crate::view! {
            <td class={class} colspan={colspan_ref}>
                <div role="alert">{message}</div>
                @if retryable {
                    <div class={actions_class}>{retry_ref}</div>
                } else if show_reset {
                    <div class={actions_class}>{reset_ref}</div>
                }
            </td>
        });
    });
}

/// 无权限与空态分开渲染：用户看到的是「无权查看」而不是「没有记录」，不出现空态动作，只有 `forbidden_actions` 给的出路。
pub(super) fn forbidden(frame: &Frame<'_>, message: &str, sink: &mut RenderSink<'_>) {
    let class = ElementKind::TABLE_FORBIDDEN.default_classes();
    let colspan = frame.span().to_string();
    let colspan_ref = colspan.as_str();
    let label_class = ElementKind::LABEL.default_classes();
    let desc_class = ElementKind::TABLE_DESCRIPTION.default_classes();
    let actions_class = ElementKind::TABLE_STATE_ACTIONS.default_classes();
    let heading = frame.table.view.forbidden_heading.get(&frame.ctx);
    let heading_ref = heading.as_str();
    let has_msg = !message.is_empty();
    let has_actions = frame.table.empty.forbidden_actions.is_some();
    line("forbidden", sink, |s| {
        let actions_view = crate::Lazy::new(|inner: &mut RenderSink<'_>| {
            if let Some(actions) = &frame.table.empty.forbidden_actions {
                actions.get(&frame.ctx).render(&frame.ctx, inner);
            }
        });
        let actions_ref = &actions_view;
        s.render(crate::view! {
            <td class={class} colspan={colspan_ref}>
                <p class={label_class}>{heading_ref}</p>
                @if has_msg {
                    <p class={desc_class}>{message}</p>
                }
                @if has_actions {
                    <div class={actions_class}>{actions_ref}</div>
                }
            </td>
        });
    });
}

/// 首屏尚未取回数据时的骨架行。骨架对辅助技术隐藏，只在第一行留一句可读的加载提示。
pub(super) fn skeleton(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    let label = frame.table.view.loading_label.get(&frame.ctx);
    let label_ref = label.as_str();
    let cell_class = ElementKind::TABLE_CELL.default_classes();
    let span = frame.span();
    for index in 0..frame.table.view.skeleton_rows {
        let mut tr_attrs = AttrBag::new()
            .class(ElementKind::TABLE_ROW.default_classes())
            .class(ElementKind::TABLE_SKELETON.default_classes())
            .data("state", "loading");
        if index == 0 {
            tr_attrs = tr_attrs.aria("busy", "true");
        }
        sink.render(crate::view! {
            <tr ..&tr_attrs>
                @for column in 0..span key=column {
                    <td class={cell_class}>
                        @if index == 0 && column == 0 {
                            <span class="kxed-sr-only" role="status">{label_ref}</span>
                        }
                        <span aria-hidden="true"></span>
                    </td>
                }
            </tr>
        });
    }
}

pub(super) fn render(frame: &Frame<'_>, sink: &mut RenderSink<'_>) {
    let empty = &frame.table.empty;
    let rendered_actions = empty
        .actions
        .as_ref()
        .map(|actions| render_with_assets(|s| actions.get(&frame.ctx).render(&frame.ctx, s)));
    let td_class = ElementKind::TABLE_EMPTY.default_classes();
    let colspan = frame.span().to_string();
    let colspan_ref = colspan.as_str();
    let label_class = ElementKind::LABEL.default_classes();
    let desc_class = ElementKind::TABLE_DESCRIPTION.default_classes();
    let actions_class = ElementKind::TABLE_STATE_ACTIONS.default_classes();

    line("empty", sink, |s| {
        if frame.state.has_active_filters() {
            let reset_url = frame.state.clear_all_filters_url();
            let has_custom_reset = rendered_actions
                .as_ref()
                .is_some_and(|(html, _)| contains_reset_href(html, &reset_url));
            if !has_custom_reset {
                let reset_attrs = AttrBag::new()
                    .class(ElementKind::BUTTON.default_classes())
                    .class(crate::sdui::schema::Variant::Default.class())
                    .attr("href", reset_url)
                    .data("livecell-navigate", "");
                let search_icon = crate::sdui::icons::search();
                let no_match = frame.ctx.sdui("sdui-no-matching-results");
                let reset_text = frame.ctx.sdui("sdui-table-reset-filters");
                let before_actions = crate::Lazy::new(|inner: &mut RenderSink<'_>| {
                    hooks::render(frame, TableHook::EmptyStateActionsBefore, inner);
                });
                s.render(crate::view! {
                    <td class={td_class} colspan={colspan_ref}>
                        <div class="kxed-empty-icon" aria-hidden="true">{&search_icon}</div>
                        <p class={label_class}>{&no_match}</p>
                        {&before_actions}
                        <div class={actions_class}>
                            <a ..&reset_attrs>{&reset_text}</a>
                        </div>
                    </td>
                });
                return;
            }
        }
        let icon = empty
            .icon
            .as_ref()
            .map_or_else(crate::sdui::feedback::empty::tray, |icon| {
                icon.get(&frame.ctx)
            });
        let heading = match &empty.heading {
            Some(heading) => heading.get(&frame.ctx),
            None => empty.message.get(&frame.ctx),
        };
        let description = empty
            .description
            .as_ref()
            .map(|d| d.get(&frame.ctx))
            .filter(|text| !text.is_empty());
        let desc_ref = description.as_deref();
        let before_actions = crate::Lazy::new(|inner: &mut RenderSink<'_>| {
            hooks::render(frame, TableHook::EmptyStateActionsBefore, inner);
        });
        let actions_html = rendered_actions.as_ref().map(|(html, assets)| {
            s.assets.extend_assets(assets);
            crate::PreEscaped(html.as_str())
        });
        let actions_html_ref = actions_html.as_ref();
        s.render(crate::view! {
            <td class={td_class} colspan={colspan_ref}>
                <div class="kxed-empty-icon" aria-hidden="true">{&icon}</div>
                <p class={label_class}>{&heading}</p>
                @if let Some(desc) = desc_ref {
                    <p class={desc_class}>{desc}</p>
                }
                {&before_actions}
                @if let Some(html) = actions_html_ref {
                    <div class={actions_class}>{html}</div>
                }
            </td>
        });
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

fn line(state: &str, sink: &mut RenderSink<'_>, body: impl Fn(&mut RenderSink<'_>)) {
    let tr_attrs = AttrBag::new()
        .class(ElementKind::TABLE_ROW.default_classes())
        .data("state", state);
    let content = crate::Lazy::new(body);
    sink.render(crate::view! {
        <tr ..&tr_attrs>{&content}</tr>
    });
}
