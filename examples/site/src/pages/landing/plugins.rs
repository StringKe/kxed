use super::{link, text};
use crate::library::{Doc, Library, Section};
use kxed::plugins::livecell::elements::{
    HtmlA, HtmlArticle, HtmlCode, HtmlDiv, HtmlH1, HtmlH2, HtmlInput, HtmlLabel, HtmlLi, HtmlNav,
    HtmlP, HtmlSection, HtmlUl, ToHtml,
};
use kxed::plugins::livecell::sdui::Html;

pub(super) fn directory(library: &Library, section: &Section) -> Html {
    let groups: Vec<_> = library.tree(section).collect();
    let links = groups.iter().map(|(name, _)| {
        HtmlA::new()
            .href(format!("#plugin-{name}"))
            .child(Html::text(name))
            .to_html()
    });
    HtmlArticle::new()
        .class("site-prose site-landing site-plugin-directory")
        .data("site-plugin-directory", "")
        .child(HtmlH1::new().child(Html::text(&section.title)).to_html())
        .child(text("site-lead", &section.lede))
        .child(link(
            "/docs/reference/plugins",
            "site-doc-index-title",
            "插件接入与 Cargo features",
        ))
        .child(
            HtmlDiv::new()
                .class("site-plugin-filter")
                .hidden(true)
                .data("site-plugin-filter", "")
                .child(
                    HtmlLabel::new()
                        .r#for("plugin-filter")
                        .child(Html::text("查找插件"))
                        .to_html(),
                )
                .child(
                    HtmlInput::new()
                        .id("plugin-filter")
                        .r#type("search")
                        .placeholder("插件名、用途或 Cargo feature")
                        .autocomplete("off")
                        .to_html(),
                )
                .to_html(),
        )
        .child(
            HtmlNav::new()
                .class("site-plugin-topics")
                .aria("label", "插件分类")
                .data("site-plugin-topics", "")
                .children(links)
                .to_html(),
        )
        .child(
            HtmlP::new()
                .attr("role", "status")
                .data("site-plugin-status", "")
                .to_html(),
        )
        .children(groups.iter().map(|(name, docs)| group(name, docs)))
        .to_html()
}

fn group(name: &str, docs: &[Doc]) -> Html {
    let rows = docs.iter().filter(|doc| !doc.is_part()).map(|doc| {
        let features = doc
            .features
            .iter()
            .take(3)
            .map(|feature| HtmlCode::new().child(Html::text(feature)).to_html());
        HtmlLi::new()
            .data("site-plugin-item", "")
            .data("site-plugin-features", doc.features.join(" "))
            .child(link(&doc.route, "site-doc-index-title", &doc.title))
            .child(text("site-lesson-summary", &doc.blurb()))
            .child(
                HtmlDiv::new()
                    .class("site-plugin-features")
                    .children(features)
                    .to_html(),
            )
            .to_html()
    });
    HtmlSection::new()
        .class("site-landing-block site-plugin-group")
        .data("site-plugin-group", "")
        .id(format!("plugin-{name}"))
        .child(HtmlH2::new().child(Html::text(name)).to_html())
        .child(
            HtmlUl::new()
                .class("site-doc-index")
                .children(rows)
                .to_html(),
        )
        .to_html()
}
