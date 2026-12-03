//! 首页部署图展示一次构建产物在两种拓扑中的位置。

use kxed::plugins::livecell::elements::{
    HtmlA, HtmlCode, HtmlDiv, HtmlFigcaption, HtmlFigure, HtmlP, HtmlSpan, ToHtml,
};
use kxed::plugins::livecell::sdui::Html;

pub(super) fn diagram() -> Html {
    HtmlFigure::new()
        .class("site-deployment")
        .aria(
            "label",
            "从 Rust 代码构建同一个可执行文件，选择单机运行或部署多实例",
        )
        .child(
            HtmlDiv::new()
                .class("site-deployment-source")
                .child(label("site-deployment-caption", "Rust 业务代码"))
                .child(
                    HtmlDiv::new()
                        .class("site-deployment-macros")
                        .children(["#[query]", "#[task]", "#[resident]"].map(code))
                        .to_html(),
                )
                .to_html(),
        )
        .child(
            HtmlDiv::new()
                .class("site-deployment-build")
                .child(code("cargo build --release"))
                .to_html(),
        )
        .child(
            HtmlDiv::new()
                .class("site-deployment-binary")
                .child(label("site-deployment-caption", "同一个可执行文件"))
                .child(code("./app"))
                .to_html(),
        )
        .child(
            HtmlDiv::new()
                .class("site-deployment-branches")
                .child(branch("单机运行", &["实例"]))
                .child(branch("多实例部署", &["实例 A", "实例 B"]))
                .to_html(),
        )
        .child(
            HtmlFigcaption::new()
                .class("site-deployment-proof")
                .child(
                    HtmlA::new()
                        .href("#cluster-run")
                        .child(Html::text("查看双实例接管实录"))
                        .to_html(),
                )
                .to_html(),
        )
        .to_html()
}

fn branch(title: &str, instances: &[&str]) -> Html {
    HtmlDiv::new()
        .class("site-deployment-branch")
        .child(label("site-deployment-mode", title))
        .child(
            HtmlDiv::new()
                .class("site-deployment-instances")
                .children(instances.iter().map(|instance| {
                    HtmlSpan::new()
                        .class("site-deployment-instance")
                        .child(Html::text(instance))
                        .to_html()
                }))
                .to_html(),
        )
        .to_html()
}

fn label(class: &str, text: &str) -> Html {
    HtmlP::new()
        .class(class.to_owned())
        .child(Html::text(text))
        .to_html()
}

fn code(text: &str) -> Html {
    HtmlCode::new().child(Html::text(text)).to_html()
}
