//! 结果面板的渲染：按来源分段的结果列表，以及加载、失败、空结果与「继续输入」四种提示。

use super::component::GlobalSearch;
use super::source::SearchResult;
use crate::sdui::overlay::DROPDOWN_TRANSITION;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{AttrBag, AttrBagExt, RenderSink, RenderSsr};

/// 面板是否有内容决定初始展开。
pub(super) fn has_content(search: &GlobalSearch) -> bool {
    let state = &search.state;
    state.status().is_loading()
        || state.status().error().is_some()
        || (state.is_searchable() && !state.results().is_empty())
        || (state.is_searchable() && state.status().is_ready())
        || (!state.term().trim().is_empty() && !state.is_searchable())
}

pub(super) fn render_to(
    search: &GlobalSearch,
    ctx: &ClosureCtx<'_>,
    panel_id: &str,
    sink: &mut RenderSink<'_>,
) {
    let state = &search.state;
    let mut panel = AttrBag::new()
        .id(panel_id)
        .class(ElementKind::GLOBAL_SEARCH_PANEL.default_classes())
        .role("listbox")
        .attr("x-ref", "panel")
        .attr("x-show", "open")
        .attr("x-cloak", "");
    for (name, value) in DROPDOWN_TRANSITION {
        panel = panel.attr(name, value);
    }
    sink.buf.push_static("<div");
    panel.write_to(sink.buf);
    sink.buf.push_static(">");

    if state.status().is_loading() {
        render_status_line(&search.loading_message.get(ctx), sink);
    }
    if let Some(error) = state.status().error() {
        render_alert_line(error.message(), sink);
    }
    if state.is_searchable() && !state.results().is_empty() {
        render_groups(state.results(), panel_id, sink);
    } else if state.is_searchable() && state.status().is_ready() {
        render_empty_line(&search.empty_message.get(ctx), sink);
    } else if !state.term().trim().is_empty() && !state.is_searchable() {
        render_empty_line(&search.hint_message.get(ctx), sink);
    }

    sink.buf.push_static("</div>");
}

/// 结果按 `group` 分段，段的先后取决于该段第一条结果的位置：数据源已经排好序，按名字重排会把排在最前的一段推到后面。
/// 键盘下标按 DOM 顺序分配，与浏览器侧 `querySelectorAll` 的遍历顺序一致。
fn render_groups(results: &[SearchResult], panel_id: &str, sink: &mut RenderSink<'_>) {
    let mut sections: Vec<(Option<&str>, Vec<&SearchResult>)> = Vec::new();
    for result in results {
        let name = result.group_name();
        match sections.iter_mut().find(|(group, _)| *group == name) {
            Some((_, members)) => members.push(result),
            None => sections.push((name, vec![result])),
        }
    }
    let mut position = 0;
    for (name, members) in sections {
        sink.buf.push_static("<div class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::GLOBAL_SEARCH_GROUP.default_classes());
        sink.buf.push_static("\">");
        if let Some(name) = name {
            sink.buf.push_static("<p class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::GLOBAL_SEARCH_GROUP_LABEL.default_classes());
            sink.buf.push_static("\">");
            sink.buf.push_escaped(name);
            sink.buf.push_static("</p>");
        }
        for member in members {
            if member.is_failure() {
                render_alert_line(member.title(), sink);
                continue;
            }
            if member.is_notice() {
                render_empty_line(member.title(), sink);
                continue;
            }
            render_option(member, panel_id, position, sink);
            position += 1;
        }
        sink.buf.push_static("</div>");
    }
}

/// 一条结果是普通链接：键盘回车走的是它自己的 click，与鼠标点击是同一条路径。
fn render_option(
    result: &SearchResult,
    panel_id: &str,
    index: usize,
    sink: &mut RenderSink<'_>,
) {
    let safe = crate::sdui::url::is_safe_href(result.url());
    let mut anchor = AttrBag::new()
        .id(format!("{panel_id}-{index}"))
        .class(ElementKind::GLOBAL_SEARCH_RESULT.default_classes())
        .role("option")
        .attr("href", if safe { result.url() } else { "#" })
        .attr("x-bind:data-kxed-active", format!("active==={index}"))
        .attr("x-bind:aria-selected", format!("active==={index}"));
    if safe {
        anchor = anchor.data("livecell-navigate", "");
    } else {
        anchor = anchor.aria("disabled", "true");
    }
    sink.buf.push_static("<a");
    anchor.write_to(sink.buf);
    sink.buf.push_static(">");
    if let Some(icon) = result.icon_html() {
        sink.buf.push_static("<span class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::GLOBAL_SEARCH_RESULT_ICON.default_classes());
        sink.buf.push_static("\" aria-hidden=\"true\">");
        icon.render_to(sink);
        sink.buf.push_static("</span>");
    }
    sink.buf.push_static("<span class=\"");
    sink.buf
        .push_attr_escaped(ElementKind::GLOBAL_SEARCH_RESULT_TEXT.default_classes());
    sink.buf.push_static("\"><span class=\"");
    sink.buf
        .push_attr_escaped(ElementKind::GLOBAL_SEARCH_RESULT_TITLE.default_classes());
    sink.buf.push_static("\">");
    sink.buf.push_escaped(result.title());
    sink.buf.push_static("</span>");
    if let Some(description) = result.description_text() {
        sink.buf.push_static("<span class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::GLOBAL_SEARCH_RESULT_DESCRIPTION.default_classes());
        sink.buf.push_static("\">");
        sink.buf.push_escaped(description);
        sink.buf.push_static("</span>");
    }
    sink.buf.push_static("</span></a>");
}

fn render_alert_line(message: &str, sink: &mut RenderSink<'_>) {
    sink.buf.push_static("<p class=\"");
    sink.buf
        .push_attr_escaped(ElementKind::GLOBAL_SEARCH_ERROR.default_classes());
    sink.buf.push_static("\" role=\"alert\">");
    sink.buf.push_escaped(message);
    sink.buf.push_static("</p>");
}

fn render_status_line(message: &str, sink: &mut RenderSink<'_>) {
    sink.buf.push_static("<p class=\"");
    sink.buf
        .push_attr_escaped(ElementKind::GLOBAL_SEARCH_STATUS.default_classes());
    sink.buf.push_static("\" role=\"status\">");
    sink.buf.push_escaped(message);
    sink.buf.push_static("</p>");
}

fn render_empty_line(message: &str, sink: &mut RenderSink<'_>) {
    sink.buf.push_static("<p class=\"");
    sink.buf
        .push_attr_escaped(ElementKind::GLOBAL_SEARCH_EMPTY.default_classes());
    sink.buf.push_static("\">");
    sink.buf.push_escaped(message);
    sink.buf.push_static("</p>");
}
