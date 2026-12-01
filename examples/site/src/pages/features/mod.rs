//! 首页核心能力交互切换展台：用 7-Tab 切换容器集中展示后端契约、异步任务、有状态实体、纯 Rust 后台、Vite 前后端分离、前端游戏框架与多实例集群。

mod data;

use super::live;
use crate::brand::{SCREEN_DARK, SCREEN_LIGHT};
use crate::demos::Host;
use crate::library::{code_block, diagram, Library};
use data::{Feature, LinkTarget, Visual, CLUSTER, FEATURES};
use kxed::plugins::livecell::elements::{
    HtmlA, HtmlButton, HtmlDd, HtmlDiv, HtmlDl, HtmlDt, HtmlH2, HtmlH3, HtmlImg, HtmlP,
    HtmlSection, ToHtml,
};
use kxed::plugins::livecell::sdui::{Html, RenderCtx};

include!(concat!(env!("OUT_DIR"), "/cluster_diagram.rs"));

pub fn linked() -> impl Iterator<Item = &'static str> {
    FEATURES
        .iter()
        .flat_map(|feature| feature.links.iter())
        .filter_map(|link| match link.target {
            LinkTarget::Doc(path) => Some(path),
            LinkTarget::Route(_) => None,
        })
}

pub fn features(library: &Library, demos: &Host, ctx: &RenderCtx<'_>) -> Html {
    let tabs = FEATURES.iter().enumerate().map(|(index, feature)| {
        HtmlButton::new()
            .r#type("button")
            .class("site-showcase-tab")
            .role("tab")
            .aria("selected", if index == 0 { "true" } else { "false" })
            .attr("x-on:click", format!("select('{index}')"))
            .attr("x-bind:aria-selected", format!("ariaSelected('{index}')"))
            .child(Html::text(feature.tab))
            .to_html()
    });
    let panels = FEATURES
        .iter()
        .enumerate()
        .map(|(index, feature)| feature_panel(library, demos, ctx, index, feature));
    HtmlSection::new()
        .class("site-home-section site-showcase")
        .attr("x-data", "siteTabs('0')")
        .child(
            HtmlDiv::new()
                .class("site-section-head")
                .child(
                    HtmlH2::new()
                        .class("site-home-heading")
                        .child(Html::text("一套连贯的全栈工程体验"))
                        .to_html(),
                )
                .child(
                    HtmlP::new()
                        .class("site-section-sub")
                        .child(Html::text(
                            "从接口契约、异步任务、有状态房间、纯 Rust 管理后台，到 Vite 前后端分离、前端游戏框架与集群扩容，全部能力共享统一契约与安全门禁。",
                        ))
                        .to_html(),
                )
                .to_html(),
        )
        .child(
            HtmlDiv::new()
                .class("site-showcase-tabs")
                .role("tablist")
                .aria("label", "核心能力展示")
                .attr("x-on:keydown", "tabKey($event)")
                .children(tabs)
                .to_html(),
        )
        .children(panels)
        .to_html()
}

fn feature_panel(
    library: &Library,
    demos: &Host,
    ctx: &RenderCtx<'_>,
    index: usize,
    feature: &Feature,
) -> Html {
    let mut copy = HtmlDiv::new()
        .class("site-feature-copy")
        .child(
            HtmlH3::new()
                .class("site-feature-title")
                .child(Html::text(feature.title))
                .to_html(),
        )
        .child(
            HtmlP::new()
                .class("site-feature-text")
                .child(Html::text(feature.text))
                .to_html(),
        );
    if !feature.terms.is_empty() {
        copy = copy.child(terms(feature.terms));
    }
    let links = feature.links.iter().map(|item| {
        let href = match item.target {
            LinkTarget::Doc(path) => library.route(path).unwrap_or("/docs"),
            LinkTarget::Route(route) => route,
        };
        HtmlA::new()
            .class("site-feature-link")
            .href(href)
            .data("livecell-navigate", "")
            .child(Html::text(item.label))
            .to_html()
    });
    let copy = copy.child(
        HtmlDiv::new()
            .class("site-feature-links")
            .children(links)
            .to_html(),
    );
    let visual = match feature.visual {
        Visual::Code(language, body) => HtmlDiv::new()
            .class("site-feature-code")
            .child(Html::dangerously_from_raw(code_block(language, body)))
            .to_html(),
        Visual::CodeDemo(language, body, demo) => HtmlDiv::new()
            .class("site-feature-stack")
            .child(
                HtmlDiv::new()
                    .class("site-feature-code")
                    .child(Html::dangerously_from_raw(code_block(language, body)))
                    .to_html(),
            )
            .child(
                HtmlP::new()
                    .class("site-feature-caption")
                    .child(Html::text(
                        "在当前进程立即试跑：点击按钮提交真实后台 Task，观察排队、进度回报与重试。",
                    ))
                    .to_html(),
            )
            .child(live::stage(demos.render(demo, *ctx)))
            .to_html(),
        Visual::Screen => HtmlA::new()
            .class("site-feature-screen")
            .href("/examples/full-admin")
            .data("livecell-navigate", "")
            .aria("label", "查看 full-admin 示例")
            .child(screen(SCREEN_LIGHT, "site-screen-light"))
            .child(screen(SCREEN_DARK, "site-screen-dark"))
            .to_html(),
        Visual::Cluster => HtmlDiv::new()
            .class("site-feature-stack")
            .child(Html::dangerously_from_raw(diagram(CLUSTER_DIAGRAM)))
            .child(
                HtmlP::new()
                    .class("site-feature-caption")
                    .child(Html::text(
                        "按环境选择组网方式（multicast / storage / seeds），全体实例共用同一份静态配置：",
                    ))
                    .to_html(),
            )
            .child(
                HtmlDiv::new()
                    .class("site-feature-code")
                    .child(Html::dangerously_from_raw(code_block("toml", CLUSTER)))
                    .to_html(),
            )
            .to_html(),
    };
    let mut panel = HtmlDiv::new()
        .class(if matches!(feature.visual, Visual::Screen) {
            "site-feature site-feature-shot"
        } else {
            "site-feature"
        })
        .role("tabpanel")
        .attr("x-show", format!("isSelected('{index}')"));
    if index > 0 {
        panel = panel.attr("x-cloak", "");
    }
    panel.child(copy.to_html()).child(visual).to_html()
}

fn terms(entries: &[(&str, &str)]) -> Html {
    let rows = entries.iter().flat_map(|(term, meaning)| {
        [
            HtmlDt::new().child(Html::text(term)).to_html(),
            HtmlDd::new().child(Html::text(meaning)).to_html(),
        ]
    });
    HtmlDl::new().class("site-terms").children(rows).to_html()
}

fn screen(src: &str, class: &str) -> Html {
    HtmlImg::new()
        .class(class.to_owned())
        .src(src.to_owned())
        .alt("full-admin 示例的分析页：近 30 天核心指标卡与销售趋势图")
        .width(2848)
        .height(1250)
        .to_html()
}
