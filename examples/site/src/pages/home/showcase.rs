//! 首页与示例页共用的在线演示橱窗。

use crate::library::example_route;
use kxed::plugins::livecell::elements::{
    HtmlA, HtmlCode, HtmlDiv, HtmlH2, HtmlH3, HtmlLi, HtmlP, HtmlSection, HtmlSpan, HtmlUl, ToHtml,
};
use kxed::plugins::livecell::sdui::Html;

pub fn demo_showcase(demos: &[crate::config::Demo]) -> Html {
    if demos.is_empty() {
        return Html::default();
    }
    let cards = demos.iter().map(|demo| {
        let (title, summary, tags): (&str, &str, &[&str]) = match demo.example.as_str() {
            "full-admin" => (
                "电商与运营管理后台",
                "完整演示商品、订单、客户 CRUD、近 30 天销售分析图表、队列与死信监控、请求调试及 TOTP 两步登录。",
                &["Fly", "SeaORM", "队列看板", "TOTP"],
            ),
            "fly-tenant" => (
                "多租户 SaaS 协作后台",
                "演示租户隔离作用域 #[tenant]、成员邀请与角色管理、对象级权限控制及跨页面即时通知推送。",
                &["多租户", "RBAC", "Procedure", "实时通知"],
            ),
            "livecell-foundation" => (
                "Livecell 协议与底座体验站",
                "演示纯 Rust 服务端状态同步、WebSocket/POST 传输回退、跨页面 DOM Morph 导航、面板布局及流式直传；完整 SDUI 组件画廊见官网 /components。",
                &["Livecell", "DOM Morph", "直传上传", "无障碍"],
            ),
            other => (other, "可直接在线操作的完整示例部署。", &["kxed", "Livecell"]),
        };
        let chips = tags.iter().map(|tag| {
            HtmlSpan::new()
                .class("site-demo-chip")
                .child(Html::text(tag))
                .to_html()
        });
        let mut card = HtmlLi::new()
            .class("site-demo-card")
            .child(
                HtmlDiv::new()
                    .class("site-demo-card-head")
                    .child(
                        HtmlH3::new()
                            .class("site-demo-card-title")
                            .child(Html::text(title))
                            .to_html(),
                    )
                    .child(
                        HtmlCode::new()
                            .class("site-demo-card-slug")
                            .child(Html::text(&demo.example))
                            .to_html(),
                    )
                    .to_html(),
            )
            .child(
                HtmlP::new()
                    .class("site-demo-card-text")
                    .child(Html::text(summary))
                    .to_html(),
            )
            .child(
                HtmlDiv::new()
                    .class("site-demo-chips")
                    .children(chips)
                    .to_html(),
            );
        if let Some(note) = &demo.note {
            card = card.child(
                HtmlP::new()
                    .class("site-demo-card-note")
                    .child(Html::text(note))
                    .to_html(),
            );
        }
        card.child(
            HtmlDiv::new()
                .class("site-demo-card-actions")
                .child(
                    HtmlA::new()
                        .class("site-button site-button-primary")
                        .href(demo.url.clone())
                        .attr("rel", "noopener")
                        .child(Html::text("打开在线演示"))
                        .to_html(),
                )
                .child(
                    HtmlA::new()
                        .class("site-button")
                        .href(example_route(&demo.example))
                        .data("livecell-navigate", "")
                        .child(Html::text("示例说明与源码"))
                        .to_html(),
                )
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
                        .child(Html::text("在线演示应用"))
                        .to_html(),
                )
                .child(
                    HtmlP::new()
                        .class("site-section-sub")
                        .child(Html::text(
                            "三个真实部署在生产容器上的完整示例应用，免本地编译即可直接在浏览器里登录体验。",
                        ))
                        .to_html(),
                )
                .to_html(),
        )
        .child(
            HtmlUl::new()
                .class("site-demo-showcase")
                .children(cards)
                .to_html(),
        )
        .to_html()
}
