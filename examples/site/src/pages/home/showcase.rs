use crate::brand::{SCREEN_DARK, SCREEN_LIGHT};
use crate::config::Demo;
use kxed::plugins::livecell::elements::{
    HtmlA, HtmlDiv, HtmlH2, HtmlH3, HtmlImg, HtmlP, HtmlSection, ToHtml,
};
use kxed::plugins::livecell::sdui::Html;

pub fn demo_showcase(demos: &[Demo]) -> Html {
    HtmlSection::new()
        .class("site-home-section site-case-section")
        .child(
            HtmlH2::new()
                .class("site-case-heading")
                .child(Html::text("精选案例"))
                .to_html(),
        )
        .child(admin_case(demos))
        .child(
            HtmlDiv::new()
                .class("site-related-cases")
                .child(case_link(
                    "/examples/site",
                    "kxed 官网与文档站",
                    "用 kxed 提供本文档站、全文搜索和交互演示。查看官网怎样缓存匿名首屏和按需挂载交互。",
                ))
                .child(case_link(
                    "/examples/procedure-cluster",
                    "双实例任务接管",
                    "用同一个可执行文件启动两个实例，验证正在执行的任务怎样由存活实例接管。",
                ))
                .to_html(),
        )
        .to_html()
}

fn admin_case(demos: &[Demo]) -> Html {
    let mut actions = HtmlDiv::new().class("site-actions");
    if let Some(demo) = demos.iter().find(|demo| demo.example == "full-admin") {
        actions = actions.child(
            HtmlA::new()
                .class("site-button site-button-primary")
                .href(demo.url.clone())
                .child(Html::text("打开在线演示"))
                .to_html(),
        );
    }
    let image = |src: &str, class: &str| {
        HtmlImg::new()
            .class(class.to_owned())
            .src(src.to_owned())
            .alt("电商后台分析页的销售指标与趋势图")
            .attr("loading", "lazy")
            .width(2848)
            .height(1250)
            .to_html()
    };
    HtmlDiv::new()
        .class("site-main-case")
        .child(
            HtmlDiv::new()
                .class("site-main-case-copy")
                .child(
                    HtmlH3::new()
                        .child(Html::text("电商运营后台"))
                        .to_html(),
                )
                .child(
                    HtmlP::new()
                        .child(Html::text(
                            "在 Fly 后台管理商品和订单、执行发货并查看销售报表。四种导航布局共用同一套 Rust 业务代码。",
                        ))
                        .to_html(),
                )
                .child(
                    actions
                        .child(
                            HtmlA::new()
                                .class("site-button")
                                .href("/examples/full-admin")
                                .data("livecell-navigate", "")
                                .child(Html::text("案例说明与源码"))
                                .to_html(),
                        )
                        .to_html(),
                )
                .to_html(),
        )
        .child(
            HtmlA::new()
                .class("site-feature-screen")
                .href("/examples/full-admin")
                .data("livecell-navigate", "")
                .aria("label", "查看电商运营后台案例")
                .child(image(SCREEN_LIGHT, "site-screen-light"))
                .child(image(SCREEN_DARK, "site-screen-dark"))
                .to_html(),
        )
        .to_html()
}

fn case_link(href: &str, title: &str, summary: &str) -> Html {
    HtmlDiv::new()
        .class("site-related-case")
        .child(
            HtmlH3::new()
                .child(
                    HtmlA::new()
                        .href(href.to_owned())
                        .data("livecell-navigate", "")
                        .child(Html::text(title))
                        .to_html(),
                )
                .to_html(),
        )
        .child(HtmlP::new().child(Html::text(summary)).to_html())
        .to_html()
}
