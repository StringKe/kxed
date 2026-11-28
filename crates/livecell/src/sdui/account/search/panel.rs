//! 结果面板的渲染：按来源分段的结果列表，以及加载、失败、空结果与「继续输入」四种提示。

use super::component::GlobalSearch;
use super::source::SearchResult;
use crate::sdui::overlay::DROPDOWN_TRANSITION;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{Html, HtmlA, HtmlDiv, HtmlP, HtmlSpan, ToHtml};

/// 面板本体连同外壳需要的信息：是否有内容决定初始展开。
pub(super) struct PanelBody {
    pub html: Html,
    pub has_content: bool,
}

pub(super) fn render(search: &GlobalSearch, ctx: &ClosureCtx<'_>, panel_id: &str) -> PanelBody {
    let state = &search.state;
    let mut children = Vec::new();
    if state.status().is_loading() {
        children.push(status_line(&search.loading_message.get(ctx)));
    }
    if let Some(error) = state.status().error() {
        children.push(alert_line(error.message()));
    }
    if state.is_searchable() && !state.results().is_empty() {
        children.extend(groups(state.results(), panel_id));
    } else if state.is_searchable() && state.status().is_ready() {
        children.push(empty_line(&search.empty_message.get(ctx)));
    } else if !state.term().trim().is_empty() && !state.is_searchable() {
        children.push(empty_line(&search.hint_message.get(ctx)));
    }
    let has_content = !children.is_empty();
    let mut panel = HtmlDiv::new()
        .id(panel_id)
        .class(ElementKind::GLOBAL_SEARCH_PANEL.default_classes())
        .role("listbox")
        .attr("x-ref", "panel")
        .attr("x-show", "open")
        .attr("x-cloak", "");
    for (name, value) in DROPDOWN_TRANSITION {
        panel = panel.attr(name, value);
    }
    let html = panel.children(children).to_html();
    PanelBody { html, has_content }
}

/// 结果按 `group` 分段，段的先后取决于该段第一条结果的位置：数据源已经排好序，按名字重排会把排在最前的一段推到后面。
/// 键盘下标按 DOM 顺序分配，与浏览器侧 `querySelectorAll` 的遍历顺序一致。
fn groups(results: &[SearchResult], panel_id: &str) -> Vec<Html> {
    let mut sections: Vec<(Option<&str>, Vec<&SearchResult>)> = Vec::new();
    for result in results {
        let name = result.group_name();
        match sections.iter_mut().find(|(group, _)| *group == name) {
            Some((_, members)) => members.push(result),
            None => sections.push((name, vec![result])),
        }
    }
    let mut position = 0;
    let mut rendered = Vec::with_capacity(sections.len());
    for (name, members) in sections {
        let mut section = HtmlDiv::new().class(ElementKind::GLOBAL_SEARCH_GROUP.default_classes());
        if let Some(name) = name {
            section = section.child(
                HtmlP::new()
                    .class(ElementKind::GLOBAL_SEARCH_GROUP_LABEL.default_classes())
                    .child(Html::text(name)),
            );
        }
        for member in members {
            if member.is_failure() {
                section = section.child(alert_line(member.title()));
                continue;
            }
            if member.is_notice() {
                section = section.child(empty_line(member.title()));
                continue;
            }
            section = section.child(option(member, panel_id, position));
            position += 1;
        }
        rendered.push(section.to_html());
    }
    rendered
}

/// 一条结果是普通链接：键盘回车走的是它自己的 click，与鼠标点击是同一条路径。
fn option(result: &SearchResult, panel_id: &str, index: usize) -> Html {
    let safe = crate::sdui::url::is_safe_href(result.url());
    let mut anchor = HtmlA::new()
        .id(format!("{panel_id}-{index}"))
        .class(ElementKind::GLOBAL_SEARCH_RESULT.default_classes())
        .role("option")
        .href(if safe { result.url() } else { "#" })
        .attr("x-bind:data-kxed-active", format!("active==={index}"))
        .attr("x-bind:aria-selected", format!("active==={index}"));
    if safe {
        anchor = anchor.data("livecell-navigate", "");
    } else {
        anchor = anchor.aria("disabled", "true");
    }
    if let Some(icon) = result.icon_html() {
        anchor = anchor.child(
            HtmlSpan::new()
                .class(ElementKind::GLOBAL_SEARCH_RESULT_ICON.default_classes())
                .aria("hidden", "true")
                .child(icon.clone()),
        );
    }
    let mut text = HtmlSpan::new()
        .class(ElementKind::GLOBAL_SEARCH_RESULT_TEXT.default_classes())
        .child(
            HtmlSpan::new()
                .class(ElementKind::GLOBAL_SEARCH_RESULT_TITLE.default_classes())
                .child(Html::text(result.title())),
        );
    if let Some(description) = result.description_text() {
        text = text.child(
            HtmlSpan::new()
                .class(ElementKind::GLOBAL_SEARCH_RESULT_DESCRIPTION.default_classes())
                .child(Html::text(description)),
        );
    }
    anchor.child(text).to_html()
}

fn alert_line(message: &str) -> Html {
    HtmlP::new()
        .class(ElementKind::GLOBAL_SEARCH_ERROR.default_classes())
        .role("alert")
        .child(Html::text(message))
        .to_html()
}

fn status_line(message: &str) -> Html {
    HtmlP::new()
        .class(ElementKind::GLOBAL_SEARCH_STATUS.default_classes())
        .role("status")
        .child(Html::text(message))
        .to_html()
}

fn empty_line(message: &str) -> Html {
    HtmlP::new()
        .class(ElementKind::GLOBAL_SEARCH_EMPTY.default_classes())
        .child(Html::text(message))
        .to_html()
}
