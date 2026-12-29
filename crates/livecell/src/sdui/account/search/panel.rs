//! 结果面板的渲染：按来源分段的结果列表，以及加载、失败、空结果与「继续输入」四种提示。

use super::component::GlobalSearch;
use super::source::SearchResult;
use crate::sdui::overlay::DROPDOWN_TRANSITION;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr, view};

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
    // 有结果时念条数；空结果与「继续输入」由那一行自己念。
    if state.is_searchable() && !state.results().is_empty() {
        panel = panel.data("kxed-results", "");
    }
    view! {
        <div ..&panel>
            {Lazy::new(|s| {
                if state.status().is_loading() {
                    render_status_line(&search.loading_message.get(ctx), s);
                }
                if let Some(error) = state.status().error() {
                    render_alert_line(error.message(), s);
                }
                if state.is_searchable() && !state.results().is_empty() {
                    render_groups(state.results(), panel_id, s);
                } else if state.is_searchable() && state.status().is_ready() {
                    render_empty_line(&search.empty_message.get(ctx), s);
                } else if !state.term().trim().is_empty() && !state.is_searchable() {
                    render_empty_line(&search.hint_message.get(ctx), s);
                }
            })}
        </div>
    }
    .render_to(sink);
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
    let group_class = ElementKind::GLOBAL_SEARCH_GROUP.default_classes();
    let label_class = ElementKind::GLOBAL_SEARCH_GROUP_LABEL.default_classes();
    let mut position = 0;
    for (name, members) in sections {
        let start = position;
        position += members
            .iter()
            .filter(|m| !m.is_failure() && !m.is_notice())
            .count();
        let members_ref = members.as_slice();
        view! {
            <div class={group_class}>
                @if let Some(name) = name {
                    <p class={label_class}>{name}</p>
                }
                {Lazy::new(|s| {
                    let mut pos = start;
                    for member in members_ref {
                        if member.is_failure() {
                            render_alert_line(member.title(), s);
                            continue;
                        }
                        if member.is_notice() {
                            render_empty_line(member.title(), s);
                            continue;
                        }
                        render_option(member, panel_id, pos, s);
                        pos += 1;
                    }
                })}
            </div>
        }
        .render_to(sink);
    }
}

/// 一条结果是普通链接：键盘回车走的是它自己的 click，与鼠标点击是同一条路径。
fn render_option(result: &SearchResult, panel_id: &str, index: usize, sink: &mut RenderSink<'_>) {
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
    let icon = result.icon_html();
    let icon_class = ElementKind::GLOBAL_SEARCH_RESULT_ICON.default_classes();
    let text_class = ElementKind::GLOBAL_SEARCH_RESULT_TEXT.default_classes();
    let title_class = ElementKind::GLOBAL_SEARCH_RESULT_TITLE.default_classes();
    let desc_class = ElementKind::GLOBAL_SEARCH_RESULT_DESCRIPTION.default_classes();
    let title = result.title();
    let description = result.description_text();
    view! {
        <a ..&anchor>
            @if let Some(icon) = &icon {
                <span class={icon_class} aria-hidden="true">{icon}</span>
            }
            <span class={text_class}>
                <span class={title_class}>{title}</span>
                @if let Some(description) = description {
                    <span class={desc_class}>{description}</span>
                }
            </span>
        </a>
    }
    .render_to(sink);
}

fn render_alert_line(message: &str, sink: &mut RenderSink<'_>) {
    let class = ElementKind::GLOBAL_SEARCH_ERROR.default_classes();
    view! {
        <p class={class} role="alert">{message}</p>
    }
    .render_to(sink);
}

fn render_status_line(message: &str, sink: &mut RenderSink<'_>) {
    let class = ElementKind::GLOBAL_SEARCH_STATUS.default_classes();
    view! {
        <p class={class} data-kxed-say="">{message}</p>
    }
    .render_to(sink);
}

fn render_empty_line(message: &str, sink: &mut RenderSink<'_>) {
    let class = ElementKind::GLOBAL_SEARCH_EMPTY.default_classes();
    view! {
        <p class={class} data-kxed-say="">{message}</p>
    }
    .render_to(sink);
}
