//! 分区总览按用途列出篇目，学习路线只出现在有明确步骤的分区。

use super::{link, plugins, quick_start, text, topics};
use crate::library::{Doc, Library, Section};
use kxed::plugins::livecell::elements::{
    HtmlArticle, HtmlH1, HtmlH2, HtmlH3, HtmlLi, HtmlSection, HtmlUl, ToHtml,
};
use kxed::plugins::livecell::sdui::Html;

pub fn overview(library: &Library, section: &Section) -> Html {
    if section.key == "plugins" {
        return plugins::directory(library, section);
    }
    let mut article = HtmlArticle::new()
        .class("site-prose site-landing")
        .child(HtmlH1::new().child(Html::text(&section.title)).to_html())
        .child(text("site-lead", &section.lede));
    let mut paths = section.paths.iter();
    if section.key == "tutorial" {
        if let Some(path) = paths.next() {
            article = article.child(quick_start(path));
        }
    }
    if paths.len() > 0 {
        let paths = paths.map(|path| {
            HtmlLi::new()
                .class("site-path")
                .child(
                    HtmlH3::new()
                        .class("site-path-title")
                        .child(Html::text(&path.title))
                        .to_html(),
                )
                .child(text("site-path-text", &path.text))
                .child(topics(path))
                .to_html()
        });
        article = article.child(
            HtmlSection::new()
                .class("site-landing-block")
                .child(HtmlH2::new().child(Html::text("按目标继续")).to_html())
                .child(
                    HtmlUl::new()
                        .class("site-path-list")
                        .children(paths)
                        .to_html(),
                )
                .to_html(),
        );
    }
    let groups = library
        .tree(section)
        .filter(|(title, _)| {
            section.key != "tutorial"
                || Some(*title) != library.quick_start().map(|path| path.title.as_str())
        })
        .map(|(title, docs)| group(title, docs));
    article.children(groups).to_html()
}

fn group(title: &str, docs: &[Doc]) -> Html {
    let rows = docs.iter().filter(|doc| !doc.is_part()).map(|doc| {
        let mut row = HtmlLi::new()
            .class("site-lesson")
            .child(link(&doc.route, "site-lesson-title", &doc.title))
            .child(text("site-lesson-summary", &doc.blurb()));
        if !doc.outcome.is_empty() {
            row = row.child(text("site-lesson-outcome", &doc.outcome));
        }
        row.to_html()
    });
    HtmlSection::new()
        .class("site-landing-block")
        .child(
            HtmlH2::new()
                .class("site-group-title")
                .child(Html::text(title))
                .to_html(),
        )
        .child(HtmlUl::new().class("site-lessons").children(rows).to_html())
        .to_html()
}
