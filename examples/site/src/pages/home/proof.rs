use kxed::plugins::livecell::elements::{
    HtmlA, HtmlButton, HtmlCode, HtmlDiv, HtmlFieldset, HtmlForm, HtmlH2, HtmlInput, HtmlLabel,
    HtmlLegend, HtmlP, HtmlPre, HtmlSection, ToHtml,
};
use kxed::plugins::livecell::sdui::Html;

const REST: &str = "/api/docs/search";
const QUERY: &str = "Livecell";
const SOURCE: &str = include_str!("../../demos/backend_rpc.rs");

pub(super) fn panel(repository: &str) -> Html {
    let snippet = SOURCE
        .split_once("#[query(")
        .and_then(|(_, after)| after.split_once(" {\n"))
        .map(|(signature, _)| format!("#[query({signature}"))
        .unwrap_or_default();
    HtmlSection::new().class("site-proof").aria("labelledby", "proof-heading")
        .child(HtmlDiv::new().class("site-proof-head")
            .child(HtmlH2::new().id("proof-heading")
                .child(Html::text("同一个查询，两种调用方式"))
                .to_html())
            .child(HtmlA::new().class("site-proof-source")
                .href(format!("{repository}/blob/main/examples/site/src/demos/backend_rpc.rs#L34"))
                .child(Html::text("查看 Rust 源码")).to_html())
            .to_html())
        .child(HtmlDiv::new().class("site-proof-grid")
            .child(HtmlDiv::new().class("site-proof-code")
                .child(text("site-proof-label", "Rust 业务函数"))
                .child(code(&snippet))
                .to_html())
            .child(form())
            .child(HtmlDiv::new().class("site-proof-result")
                .child(HtmlP::new().class("site-proof-label").data("site-proof-status", "")
                    .attr("role", "status")
                    .child(Html::text("JSON 响应样例")).to_html())
                .child(HtmlPre::new()
                    .child(HtmlCode::new().data("site-proof-output", "")
                        .child(Html::text("{\n  \"hits\": [\n    { \"title\": \"Livecell\",\n      \"route\": \"/docs/reference/livecell\" }\n  ]\n}"))
                        .to_html())
                    .to_html())
                .to_html())
            .to_html())
        .to_html()
}

fn form() -> Html {
    let options = [("rest", "REST"), ("rpc", "RPC")]
        .into_iter()
        .map(|(value, label)| {
            let input = HtmlInput::new()
                .r#type("radio")
                .name("protocol")
                .value(value);
            let input = if value == "rest" {
                input.checked()
            } else {
                input
            };
            HtmlLabel::new()
                .child(input.to_html())
                .child(Html::text(label))
                .to_html()
        });
    HtmlForm::new()
        .class("site-proof-form")
        .action(REST)
        .method("get")
        .data("site-proof-form", "")
        .child(
            HtmlFieldset::new()
                .class("site-proof-modes")
                .data("site-proof-modes", "")
                .hidden(true)
                .child(HtmlLegend::new().child(Html::text("调用方式")).to_html())
                .children(options)
                .to_html(),
        )
        .child(
            HtmlP::new()
                .class("site-proof-endpoint")
                .data("site-proof-endpoint", "")
                .child(Html::text("GET /api/docs/search"))
                .to_html(),
        )
        .child(
            HtmlLabel::new()
                .r#for("proof-query")
                .child(Html::text("搜索关键词"))
                .to_html(),
        )
        .child(
            HtmlInput::new()
                .id("proof-query")
                .name("query")
                .r#type("search")
                .value(QUERY)
                .maxlength(40)
                .required()
                .autocomplete("off")
                .to_html(),
        )
        .child(
            HtmlButton::new()
                .class("site-button site-proof-submit")
                .r#type("submit")
                .child(Html::text("发送请求"))
                .to_html(),
        )
        .to_html()
}

fn text(class: &str, value: &str) -> Html {
    HtmlP::new()
        .class(class.to_owned())
        .child(Html::text(value))
        .to_html()
}

fn code(value: &str) -> Html {
    HtmlPre::new()
        .child(HtmlCode::new().child(Html::text(value)).to_html())
        .to_html()
}
