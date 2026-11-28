use crate::library::{Doc, Library, Section};
use kxed::plugins::livecell::elements::{
    HtmlA, HtmlDiv, HtmlLi, HtmlNav, HtmlOl, HtmlP, HtmlSpan, HtmlUl, ToHtml,
};
use kxed::plugins::livecell::sdui::Html;

pub fn breadcrumb(items: &[(&str, Option<&str>)]) -> Html {
    let nodes = items.iter().enumerate().map(|(index, (label, href))| {
        let inner = match href {
            Some(href) => HtmlA::new()
                .class("site-breadcrumb-link")
                .href((*href).to_owned())
                .data("livecell-navigate", "")
                .child(Html::text(label))
                .to_html(),
            None => HtmlSpan::new()
                .class("site-breadcrumb-current")
                .aria("current", "page")
                .child(Html::text(label))
                .to_html(),
        };
        let mut li = HtmlLi::new().class("site-breadcrumb-item");
        if index > 0 {
            li = li.child(
                HtmlSpan::new()
                    .class("site-breadcrumb-sep")
                    .aria("hidden", "true")
                    .child(Html::text("/"))
                    .to_html(),
            );
        }
        li.child(inner).to_html()
    });
    HtmlNav::new()
        .class("site-breadcrumb")
        .aria("label", "当前位置")
        .child(
            HtmlOl::new()
                .class("site-breadcrumb-list")
                .children(nodes)
                .to_html(),
        )
        .to_html()
}

pub(super) fn doc_breadcrumb(section: &Section, doc: &Doc, parent: Option<&Doc>) -> Html {
    match parent {
        Some(parent) => breadcrumb(&[
            ("文档", Some("/docs")),
            (&section.title, Some(&section.landing)),
            (&parent.title, Some(&parent.route)),
            (&doc.title, None),
        ]),
        None => breadcrumb(&[
            ("文档", Some("/docs")),
            (&section.title, Some(&section.landing)),
            (&doc.title, None),
        ]),
    }
}

/// 拆分长文档子页顶部的上下文提示条：标明当前小节序号并提供整篇文档返回入口。
pub(super) fn part_banner(library: &Library, parent: &Doc, current: &Doc) -> Html {
    let parts = library.parts(parent);
    let pos = parts
        .iter()
        .position(|item| item.route == current.route)
        .map_or(1, |idx| idx + 1);
    let parent_link = HtmlA::new()
        .class("site-part-parent")
        .href(parent.route.clone())
        .data("livecell-navigate", "")
        .child(Html::text(&parent.title))
        .to_html();
    HtmlDiv::new()
        .class("site-part-banner")
        .child(
            HtmlSpan::new()
                .class("site-part-badge")
                .child(Html::text(&format!("第 {pos} / {} 节", parts.len())))
                .to_html(),
        )
        .child(
            HtmlSpan::new()
                .class("site-part-context")
                .child(Html::text("所属整篇文档："))
                .child(parent_link)
                .to_html(),
        )
        .to_html()
}

pub(super) fn parts_list(library: &Library, doc: &Doc) -> Html {
    render_parts(library, doc, None, "本文章节", "本文章节")
}

pub(super) fn parts_switcher(library: &Library, parent: &Doc, current: &Doc) -> Html {
    let title = format!("{} · 全部章节", parent.title);
    render_parts(
        library,
        parent,
        Some(&current.route),
        "同篇其他章节",
        &title,
    )
}

fn render_parts(
    library: &Library,
    parent: &Doc,
    current_route: Option<&str>,
    aria_label: &str,
    heading: &str,
) -> Html {
    let items = library
        .parts(parent)
        .iter()
        .enumerate()
        .map(|(index, part)| {
            let mut link = HtmlA::new()
                .class("site-parts-link")
                .href(part.route.clone())
                .data("livecell-navigate", "")
                .child(
                    HtmlSpan::new()
                        .class("site-parts-num")
                        .child(Html::text(&format!("{:02}", index + 1)))
                        .to_html(),
                )
                .child(
                    HtmlSpan::new()
                        .class("site-parts-name")
                        .child(Html::text(&part.title))
                        .to_html(),
                )
                .child(
                    HtmlSpan::new()
                        .class("site-parts-arrow")
                        .aria("hidden", "true")
                        .child(Html::text("->"))
                        .to_html(),
                );
            if current_route == Some(part.route.as_str()) {
                link = link.aria("current", "page");
            }
            HtmlLi::new()
                .class("site-parts-item")
                .child(link.to_html())
                .to_html()
        });
    HtmlNav::new()
        .class("site-parts")
        .aria("label", aria_label)
        .child(
            HtmlP::new()
                .class("site-parts-title")
                .child(Html::text(heading))
                .to_html(),
        )
        .child(
            HtmlUl::new()
                .class("site-parts-list")
                .children(items)
                .to_html(),
        )
        .to_html()
}
