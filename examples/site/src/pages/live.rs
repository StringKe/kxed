//! 首页上运行后端能力的实时交互沙盒：kxed.dev 本身就是一个 kxed 应用，四个面板连接真实进程内的 Procedure、Resident、Event 与 Cron。

use crate::demos::Host;
use crate::library::{DemoBlock, Library};
use kxed::plugins::livecell::elements::{
    HtmlA, HtmlCode, HtmlDiv, HtmlH2, HtmlH3, HtmlP, HtmlSection, ToHtml,
};
use kxed::plugins::livecell::sdui::{Html, RenderCtx};

/// 首页挂载的全部实时示例：首屏用 `presence/viewers`，能力展台用 `task/doc-stats`，本节 2×2 网格展示其余四个核心后端机制。
const DEMOS: [&str; 6] = [
    "task/doc-stats",
    "presence/viewers",
    "event/fan-out",
    "cron/heartbeat",
    "resident/likes",
    "rpc/docs-search",
];

struct Card {
    demo: &'static str,
    badge: &'static str,
    title: &'static str,
    text: &'static str,
    link: (&'static str, &'static str),
}

const CARDS: [Card; 4] = [
    Card {
        demo: "rpc/docs-search",
        badge: "#[query]",
        title: "Procedure 双模检索",
        text: "同一个 #[query] 同时暴露 GET /api/docs/search 与 POST /_rpc/docs.search，实时检索站内文档并展示请求与响应 JSON。",
        link: ("读 Procedure 教程", "docs/guide/23-procedures.md"),
    },
    Card {
        demo: "resident/likes",
        badge: "#[resident]",
        title: "有状态实体计数",
        text: "点赞计数托管在单实例 Resident 中，并发点击按到达顺序串行更新内存状态并广播给所有打开的页面。",
        link: ("读 Resident 教程", "docs/guide/06-residents.md"),
    },
    Card {
        demo: "event/fan-out",
        badge: "#[event]",
        title: "事件多订阅者扇出",
        text: "调用一次 ctx.emit 发布领域事件，三个独立的 #[on] 订阅者各自异步处理并把执行记录实时推回面板。",
        link: ("读事件教程", "docs/guide/07-events.md"),
    },
    Card {
        demo: "cron/heartbeat",
        badge: "App::cron",
        title: "周期计划真实心跳",
        text: "当前站点进程内注册的每分钟 Cron 调度器，下方展示最近一次真实触发时刻与下一轮倒计时。",
        link: ("读定时任务教程", "docs/guide/05-cron.md"),
    },
];

const EXTRA_LINKS: [&str; 1] = ["docs/guide/03-websocket.md"];

pub fn linked() -> impl Iterator<Item = &'static str> {
    CARDS.iter().map(|card| card.link.1).chain(EXTRA_LINKS)
}

pub fn blocks() -> Vec<DemoBlock> {
    DEMOS
        .iter()
        .map(|name| DemoBlock {
            name: (*name).to_owned(),
            code: String::new(),
        })
        .collect()
}

pub fn stage(html: Html) -> Html {
    HtmlDiv::new()
        .class("site-demo")
        .child(
            HtmlDiv::new()
                .class("site-demo-stage")
                .attr("role", "group")
                .aria("label", "实时示例")
                .child(html)
                .to_html(),
        )
        .to_html()
}

pub fn section(library: &Library, demos: &Host, ctx: &RenderCtx<'_>) -> Html {
    let cards = CARDS.iter().map(|card| {
        let link = library.route(card.link.1).unwrap_or("/docs");
        HtmlDiv::new()
            .class("site-home-live-card")
            .child(
                HtmlDiv::new()
                    .class("site-home-live-head")
                    .child(
                        HtmlH3::new()
                            .class("site-capability-title")
                            .child(Html::text(card.title))
                            .to_html(),
                    )
                    .child(
                        HtmlCode::new()
                            .class("site-live-badge")
                            .child(Html::text(card.badge))
                            .to_html(),
                    )
                    .to_html(),
            )
            .child(HtmlP::new().child(Html::text(card.text)).to_html())
            .child(stage(demos.render(card.demo, *ctx)))
            .child(
                HtmlA::new()
                    .class("site-feature-link")
                    .href(link.to_owned())
                    .data("livecell-navigate", "")
                    .child(Html::text(card.link.0))
                    .to_html(),
            )
            .to_html()
    });
    HtmlSection::new()
        .class("site-home-section")
        .child(
            HtmlDiv::new()
                .class("site-section-head")
                .child(
                    HtmlH2::new()
                        .class("site-home-heading")
                        .child(Html::text("这个站点自己在运行"))
                        .to_html(),
                )
                .child(
                    HtmlP::new()
                        .class("site-section-sub")
                        .child(Html::text(
                            "kxed.dev 本身就是一个单 binary 的 kxed 应用（源码在 examples/site），下面四个交互沙盒直接连接当前服务进程的真实后端能力。",
                        ))
                        .to_html(),
                )
                .to_html(),
        )
        .child(
            HtmlDiv::new()
                .class("site-home-live")
                .children(cards)
                .to_html(),
        )
        .to_html()
}
