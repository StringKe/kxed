use crate::catalog::Example;
use crate::library::example_route;
use kxed::plugins::livecell::elements::{HtmlA, HtmlDiv, HtmlH4, HtmlLi, HtmlP, ToHtml};
use kxed::plugins::livecell::sdui::Html;

pub(super) const LOCAL_RUN: &str = "example-local";
pub(super) const ONLINE_DEMO: &str = "example-online";

pub(super) fn source_url(repository: &str, example: &Example) -> String {
    format!("{repository}/tree/main/examples/{}", example.name)
}

pub(super) fn card(example: &Example) -> Html {
    let route = example_route(&example.name);
    let mut actions = HtmlDiv::new().class("site-example-actions");
    if let Some(demo) = &example.demo {
        let (href, label) = if demo.note.is_some() {
            (format!("{route}#{ONLINE_DEMO}"), "演示与登录说明")
        } else {
            (demo.url.clone(), "在线体验")
        };
        actions = actions.child(
            HtmlA::new()
                .href(href)
                .class("site-example-open")
                .aria("label", format!("{label} {}", example.title))
                .child(Html::text(label))
                .to_html(),
        );
    }
    let run = HtmlA::new()
        .href(format!("{route}#{LOCAL_RUN}"))
        .class("site-example-open")
        .aria("label", format!("本地运行：{}", example.title))
        .child(Html::text("本地运行"))
        .to_html();
    HtmlLi::new()
        .class("site-example-row")
        .child(
            HtmlDiv::new()
                .class("site-example-row-copy")
                .child(
                    HtmlH4::new()
                        .class("site-example-name")
                        .child(
                            HtmlA::new()
                                .href(route)
                                .data("livecell-navigate", "")
                                .child(Html::text(&example.title))
                                .to_html(),
                        )
                        .to_html(),
                )
                .child(
                    HtmlP::new()
                        .class("site-example-summary")
                        .child(Html::text(&example.summary))
                        .to_html(),
                )
                .to_html(),
        )
        .child(actions.child(run).to_html())
        .to_html()
}
