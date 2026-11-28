//! 示例目录里的一张卡，以及示例页共用的源码链接与克隆块。

use crate::catalog::{clone_command, Example};
use crate::library::{code_block, example_route};
use kxed::plugins::livecell::elements::{HtmlA, HtmlDiv, HtmlLi, HtmlP, HtmlSpan, ToHtml};
use kxed::plugins::livecell::sdui::Html;

pub fn source_url(repository: &str, example: &Example) -> String {
    format!("{repository}/tree/main/examples/{}", example.name)
}

pub fn clone_block(repository: &str) -> String {
    code_block("bash", &clone_command(repository))
}

pub fn card(example: &Example, repository: &str) -> Html {
    let mut meta = HtmlDiv::new().class("site-example-meta").child(
        HtmlSpan::new()
            .class("site-example-tag")
            .child(Html::text(&format!("端口 {}", example.ports)))
            .to_html(),
    );
    if let Some(demo) = &example.demo {
        meta = meta.child(
            HtmlA::new()
                .class("site-example-tag site-example-demo")
                .href(demo.url.clone())
                .attr("rel", "noopener")
                .child(Html::text("在线演示"))
                .to_html(),
        );
    }
    meta = meta.child(
        HtmlA::new()
            .class("site-example-source")
            .href(source_url(repository, example))
            .attr("rel", "noopener")
            .child(Html::text("源码 ->"))
            .to_html(),
    );
    HtmlLi::new()
        .class("site-example-card")
        .child(
            HtmlA::new()
                .class("site-example-name")
                .href(example_route(&example.name))
                .data("livecell-navigate", "")
                .child(Html::text(&example.name))
                .to_html(),
        )
        .child(
            HtmlP::new()
                .class("site-example-summary")
                .child(Html::text(example.brief()))
                .to_html(),
        )
        .child(meta.to_html())
        .to_html()
}
