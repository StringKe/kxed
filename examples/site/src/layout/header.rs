//! 三段式吸顶顶栏：左侧品牌与版本胶囊，中间宽幅命令面板搜索框，右侧核心一级导航、主题切换与 GitHub 链接；窄屏栏目收进左侧抽屉。
//! 搜索浮层由 `⌘K`、`Ctrl+K` 或 `/` 打开，开合、键盘导航与焦点归还在站点脚本的 `siteSearch` 里。

use super::{icons, sidebar, Place, Shell};
use crate::brand;
use crate::library::Library;
use kxed::plugins::livecell::elements::{
    HtmlA, HtmlButton, HtmlDiv, HtmlHeader, HtmlKbd, HtmlLi, HtmlNav, HtmlP, HtmlSpan, HtmlUl,
    ToHtml,
};
use kxed::plugins::livecell::sdui::{
    ActionChrome, Closure, Drawer, DrawerPlacement, GlobalSearch, GlobalSearchState, Html,
    RenderCtx, Schema, SchemaRender, Variant,
};
use std::time::Duration;

pub fn version_badge(pkg_version: &str) -> String {
    format!("v{pkg_version}")
}

pub fn header(ctx: &RenderCtx<'_>, shell: &Shell<'_>) -> Html {
    let drawer = HtmlDiv::new()
        .class("site-drawer")
        .child(drawer(ctx, shell));
    let start = HtmlDiv::new()
        .class("site-header-start")
        .child(drawer.to_html())
        .child(
            HtmlA::new()
                .class("site-brand")
                .href("/")
                .data("livecell-navigate", "")
                .aria("label", "kxed 首页")
                .child(brand::logo("site-brand-logo"))
                .to_html(),
        )
        .child(
            HtmlSpan::new()
                .class("site-version-pill")
                .child(Html::text(&version_badge(env!("CARGO_PKG_VERSION"))))
                .to_html(),
        );
    let center = HtmlDiv::new()
        .class("site-header-center")
        .child(search_trigger());
    let end = HtmlDiv::new()
        .class("site-header-end")
        .child(site_nav(shell))
        .child(
            HtmlSpan::new()
                .class("site-header-sep")
                .aria("hidden", "true")
                .to_html(),
        )
        .child(theme_button())
        .child(
            HtmlA::new()
                .class("site-icon-button")
                .href(shell.library.repository.clone())
                .attr("rel", "noopener")
                .aria("label", "GitHub 仓库")
                .title("GitHub 仓库")
                .child(Html::dangerously_from_raw(icons::GITHUB))
                .to_html(),
        );
    HtmlHeader::new()
        .class("site-header")
        .child(
            HtmlDiv::new()
                .class("site-header-inner")
                .child(start.to_html())
                .child(center.to_html())
                .child(end.to_html())
                .to_html(),
        )
        .to_html()
}

fn site_nav(shell: &Shell<'_>) -> Html {
    let link = |label: &str, href: &str, current: bool| {
        let mut link = HtmlA::new()
            .class("site-nav-link")
            .href(href)
            .data("livecell-navigate", "")
            .child(Html::text(label));
        if current {
            link = link.aria("current", "page");
        }
        link.to_html()
    };
    let in_tutorial = matches!(shell.place, Place::Section(open) if open.key == "tutorial");
    let in_concepts = matches!(shell.place, Place::Section(open) if open.key == "concepts");
    let in_reference = matches!(shell.place, Place::Section(open) if open.key == "reference");
    let in_docs = matches!(shell.place, Place::Docs)
        || matches!(
            shell.place,
            Place::Section(open) if !matches!(open.key.as_str(), "tutorial" | "concepts" | "reference")
        );
    let route_or = |key: &str, fallback: &'static str| {
        shell
            .library
            .section_by_key(key)
            .map_or(fallback, |section| section.landing.as_str())
    };
    HtmlNav::new()
        .class("site-nav")
        .aria("label", "主导航")
        .child(link(
            "教程",
            route_or("tutorial", "/docs/guide"),
            in_tutorial,
        ))
        .child(link(
            "概念",
            route_or("concepts", "/docs/concepts"),
            in_concepts,
        ))
        .child(link(
            "参考与插件",
            route_or("reference", "/docs/reference"),
            in_reference,
        ))
        .child(link("文档总览", "/docs", in_docs))
        .child(link(
            "示例",
            "/examples",
            matches!(shell.place, Place::Examples),
        ))
        .to_html()
}

/// 窄屏的抽屉：顶栏的栏目列在最上面，其下是当前大区的左栏目录。
fn drawer(ctx: &RenderCtx<'_>, shell: &Shell<'_>) -> Html {
    let mut trigger = ActionChrome::new("打开导航");
    trigger.icon = Some(Closure::value(Html::dangerously_from_raw(icons::MENU)));
    trigger.hidden_label = Closure::value(true);
    trigger.variant = Closure::value(Variant::Ghost);
    trigger
        .extra_classes
        .push(Closure::value("site-menu-button".to_owned()));
    let body = Html::fragment([
        sidebar::sections_nav(shell.library, shell.place),
        shell
            .sidebar
            .clone()
            .unwrap_or_else(|| sidebar::docs_home_sidebar(shell.library)),
    ]);
    ctx.render(
        Drawer::make("docs-nav")
            .heading("导航")
            .placement(DrawerPlacement::Start)
            .trigger_chrome(trigger)
            .schema(Schema::new().html(body)),
    )
}

/// 搜索框空着时列出的入口：先读哪几篇，仓库路径对应发布的文档，没发布时启动即失败（见 `pages::linked`）。
const SUGGESTED: [&str; 4] = [
    "docs/guide/01-start.md",
    "docs/guide/23-procedures.md",
    "docs/MODEL.md",
    "docs/CONFIGURATION.md",
];

const QUICK_QUERIES: [&str; 6] = [
    "#[query]",
    "#[task]",
    "#[resident]",
    "database.url",
    "Fly",
    "集群扩容",
];

pub fn suggested() -> impl Iterator<Item = &'static str> {
    SUGGESTED.into_iter()
}

/// 空查询与无结果状态共用的引导面板：提供一键填入的热门检索词与核心文档直达。
fn suggestions(library: &Library) -> Html {
    let chips = QUICK_QUERIES.iter().map(|term| {
        HtmlButton::new()
            .r#type("button")
            .class("site-search-chip")
            .data("site-query", *term)
            .attr("x-on:click", "fillChip($event)")
            .child(Html::text(term))
            .to_html()
    });
    let items = SUGGESTED
        .iter()
        .filter_map(|path| library.doc(library.route(path)?))
        .map(|doc| {
            let mut link = HtmlA::new()
                .class("site-search-suggest-link")
                .href(doc.route.clone())
                .data("livecell-navigate", "")
                .child(
                    HtmlSpan::new()
                        .class("site-search-suggest-name")
                        .child(Html::text(&doc.title))
                        .to_html(),
                );
            if !doc.summary.is_empty() {
                link = link.child(
                    HtmlSpan::new()
                        .class("site-search-suggest-note")
                        .child(Html::text(&doc.summary))
                        .to_html(),
                );
            }
            HtmlLi::new().child(link.to_html()).to_html()
        });
    HtmlDiv::new()
        .class("site-search-suggest")
        .child(
            HtmlDiv::new()
                .class("site-search-chips-block")
                .child(
                    HtmlP::new()
                        .class("site-search-suggest-title")
                        .child(Html::text("试试搜这些关键词"))
                        .to_html(),
                )
                .child(
                    HtmlDiv::new()
                        .class("site-search-chips")
                        .children(chips)
                        .to_html(),
                )
                .to_html(),
        )
        .child(
            HtmlP::new()
                .class("site-search-suggest-title")
                .child(Html::text("常用直达入口"))
                .to_html(),
        )
        .child(HtmlUl::new().children(items).to_html())
        .to_html()
}

fn search_trigger() -> Html {
    let trigger = HtmlButton::new()
        .r#type("button")
        .class("site-search-trigger")
        .aria("haspopup", "dialog")
        .aria("label", "搜索文档")
        .attr("x-on:click", "show()")
        .child(
            HtmlSpan::new()
                .class("site-search-icon")
                .child(Html::dangerously_from_raw(icons::SEARCH))
                .to_html(),
        )
        .child(
            HtmlSpan::new()
                .class("site-search-label")
                .child(Html::text("搜索文档、#[query]、配置键与插件..."))
                .to_html(),
        )
        .child(
            HtmlKbd::new()
                .class("site-search-key")
                .aria("hidden", "true")
                .child(Html::text("⌘K"))
                .to_html(),
        );
    HtmlDiv::new()
        .class("site-search")
        .child(trigger.to_html())
        .to_html()
}

/// 挂在 `.site` 顶层的全屏搜索模态框：输入框是 SDUI `GlobalSearch`，结果由服务端按输入取回。
pub fn search_modal(ctx: &RenderCtx<'_>, library: &Library, search: &GlobalSearchState) -> Html {
    let input = ctx.render(
        GlobalSearch::make(search)
            .label("搜索文档")
            .placeholder("输入关键词，如 #[query]、database.url、SeaORM 或报错信息")
            .debounce(Duration::from_millis(120))
            .hint_message("按大区与分组实时列出命中的标题、小节与正文")
            .empty_message("没有找到直接匹配的条目，可以换个短词或点击下方推荐关键词"),
    );
    let hints = HtmlDiv::new()
        .class("site-search-hints")
        .aria("hidden", "true")
        .child(hint("Up / Down", "上下移动"))
        .child(hint("Enter", "打开"))
        .child(hint("Esc", "关闭"));
    let dialog = HtmlDiv::new()
        .class("site-search-dialog")
        .role("dialog")
        .aria("modal", "true")
        .aria("label", "搜索文档")
        .attr("x-on:click", "pick($event)")
        .attr("x-on:keydown.capture", "dialogKey($event)")
        .child(input)
        .child(suggestions(library))
        .child(
            HtmlButton::new()
                .r#type("button")
                .class("site-search-close")
                .aria("label", "关闭搜索")
                .attr("x-on:click", "hide()")
                .child(Html::dangerously_from_raw(icons::CLOSE))
                .to_html(),
        )
        .child(hints.to_html());
    HtmlDiv::new()
        .class("site-search-overlay")
        .attr("x-on:click.self", "hide()")
        .child(dialog.to_html())
        .to_html()
}

fn hint(key: &str, label: &str) -> Html {
    HtmlSpan::new()
        .class("site-search-hint")
        .child(HtmlKbd::new().child(Html::text(key)).to_html())
        .child(Html::text(label))
        .to_html()
}

fn theme_button() -> Html {
    let icon = |show: &str, svg: &str, cloak: bool| {
        let mut span = HtmlSpan::new()
            .class("site-theme-icon")
            .attr("x-show", show);
        if cloak {
            span = span.attr("x-cloak", "");
        }
        span.child(Html::dangerously_from_raw(svg)).to_html()
    };
    HtmlButton::new()
        .r#type("button")
        .class("site-icon-button")
        .attr("x-data", "siteTheme")
        .attr("x-on:click", "cycle()")
        .aria("label", "配色：跟随系统，点击切换")
        .attr("x-bind:aria-label", "label()")
        .attr("x-bind:title", "title()")
        .child(icon("isLight()", icons::SUN, true))
        .child(icon("isDark()", icons::MOON, true))
        .child(icon("isSystem()", icons::DESKTOP, false))
        .to_html()
}
