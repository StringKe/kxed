//! 全站共用的页面骨架：顶栏、左栏目录、正文与本页目录三栏，以及正文底部的上一篇下一篇和站点页脚。
//! 窄屏下顶栏栏目与左栏一并收进抽屉，本页目录收成正文上方的展开列表。

mod footer;
mod header;
pub mod icons;
mod sidebar;
#[cfg(test)]
mod tests;

pub use footer::linked as footer_links;
pub use header::{suggested as search_links, version_badge};
pub use sidebar::{components_sidebar, docs_home_sidebar, examples_sidebar, mobile_toc, sidebar};

use crate::library::{pieces, Doc, Library, Piece, Section, TocEntry};
use kxed::plugins::livecell::elements::{
    HtmlA, HtmlAside, HtmlDiv, HtmlFooter, HtmlMain, HtmlNav, HtmlSpan, ToHtml,
};
use kxed::plugins::livecell::sdui::{GlobalSearchState, Html, RenderCtx};

/// 当前页在站点里的位置，决定顶栏哪个栏目高亮。
#[derive(Clone, Copy)]
pub enum Place<'a> {
    Home,
    /// 文档导览首页 `/docs`。
    Docs,
    /// 找不到的页面：顶栏不选中任何栏目。
    Missing,
    Section(&'a Section),
    Components,
    Examples,
}

pub struct Shell<'a> {
    pub library: &'a Library,
    pub place: Place<'a>,
    pub search: &'a GlobalSearchState,
    pub sidebar: Option<Html>,
    pub main: Html,
    pub toc: &'a [TocEntry],
}

pub fn shell(ctx: &RenderCtx<'_>, shell: Shell<'_>) -> Html {
    let docs = shell.sidebar.is_some();
    // 本页目录不足两条时右栏没有可导航的内容，收起它把宽度还给正文。
    let toc = docs && shell.toc.len() >= 2;
    let mut body = HtmlDiv::new().class("site-body");
    if let Some(sidebar) = &shell.sidebar {
        body = body.class("site-body-docs");
        if !toc {
            body = body.class("site-body-no-toc");
        }
        body = body.child(
            HtmlAside::new()
                .class("site-sidebar")
                .aria("label", "文档目录")
                .child(sidebar.clone())
                .to_html(),
        );
    }
    let main = HtmlMain::new().class("site-main").id("main").tabindex(-1);
    body = body.child(main.child(shell.main.clone()).to_html());
    if toc {
        body = body.child(
            HtmlAside::new()
                .class("site-toc")
                .aria("label", "本页目录")
                .child(sidebar::toc(shell.toc))
                .to_html(),
        );
    }
    let skip_link = HtmlA::new()
        .class("site-skip-link")
        .href("#main")
        .child(Html::text("跳至正文"))
        .to_html();
    let mut site = HtmlDiv::new()
        .class("site")
        .attr("x-data", "siteSearch")
        .attr("x-on:keydown.window", "hotkey($event)")
        .child(skip_link)
        .child(header::header(ctx, &shell))
        .child(header::search_modal(ctx, shell.library, shell.search))
        .child(body.to_html());
    if !docs {
        site = site.child(footer::footer(shell.library));
    }
    site.to_html()
}

/// 窄屏的本页目录放在标题与导语之后、第一个二级标题之前；没有二级标题的页面放在最前。
/// `demo` 按示例名给出预览的 HTML，换进正文里示例框的占位符。
pub fn with_mobile_toc(html: &str, toc: &[TocEntry], demo: impl Fn(&str) -> Html) -> Html {
    let at = html.find("<h2").unwrap_or(0);
    Html::fragment([
        with_demos(&html[..at], &demo),
        mobile_toc(toc),
        with_demos(&html[at..], &demo),
    ])
}

fn with_demos(html: &str, demo: &impl Fn(&str) -> Html) -> Html {
    Html::fragment(pieces(html).into_iter().map(|piece| match piece {
        Piece::Html(html) => Html::dangerously_from_raw(html.to_owned()),
        Piece::Demo(name) => demo(&name),
    }))
}

/// 文档正文底部：上一篇、下一篇按阅读顺序且不越过大区，右侧一个不显眼的编辑链接（生成的页面没有源文件，不给）。
pub fn doc_footer(previous: Option<&Doc>, next: Option<&Doc>, edit: Option<&str>) -> Html {
    let pager_link = |target: Option<&Doc>, class: &str, label: &str, icon: &str, before: bool| {
        let Some(target) = target else {
            return HtmlSpan::new().class("site-pager-gap").to_html();
        };
        let icon = HtmlSpan::new()
            .class("site-pager-icon")
            .aria("hidden", "true")
            .child(Html::dangerously_from_raw(icon))
            .to_html();
        let text = HtmlSpan::new()
            .class("site-pager-text")
            .child(
                HtmlSpan::new()
                    .class("site-pager-label")
                    .child(Html::text(label))
                    .to_html(),
            )
            .child(
                HtmlSpan::new()
                    .class("site-pager-title")
                    .child(Html::text(&target.title))
                    .to_html(),
            )
            .to_html();
        let link = HtmlA::new()
            .class(format!("site-pager-link {class}"))
            .href(target.route.clone())
            .data("livecell-navigate", "");
        let link = if before {
            link.child(icon).child(text)
        } else {
            link.child(text).child(icon)
        };
        link.to_html()
    };
    let mut footer = HtmlFooter::new().class("site-doc-footer");
    if previous.is_some() || next.is_some() {
        footer = footer.child(
            HtmlNav::new()
                .class("site-pager")
                .aria("label", "上一篇与下一篇")
                .child(pager_link(
                    previous,
                    "site-pager-previous",
                    "上一篇",
                    icons::ARROW_LEFT,
                    true,
                ))
                .child(pager_link(
                    next,
                    "site-pager-next",
                    "下一篇",
                    icons::ARROW_RIGHT,
                    false,
                ))
                .to_html(),
        );
    }
    if let Some(edit) = edit {
        footer = footer.child(
            HtmlA::new()
                .class("site-edit-link")
                .href(edit.to_owned())
                .attr("rel", "noopener")
                .child(Html::dangerously_from_raw(icons::EDIT))
                .child(Html::text("在 GitHub 上编辑此页"))
                .to_html(),
        );
    }
    footer.to_html()
}
