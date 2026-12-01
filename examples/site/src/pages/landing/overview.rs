//! 单个文档大区的总览页：推荐学习路线与按阅读顺序排列的全部篇目。

use super::{link, text};
use crate::library::{Doc, Library, Section};
use kxed::plugins::livecell::elements::{
    HtmlArticle, HtmlDiv, HtmlH1, HtmlH2, HtmlH3, HtmlLi, HtmlOl, HtmlP, HtmlSection, HtmlSpan,
    HtmlUl, ToHtml,
};
use kxed::plugins::livecell::sdui::Html;

pub fn overview(library: &Library, section: &Section) -> Html {
    let first = library.first(section);
    let paths = section.paths.iter().map(|path| {
        let steps = path.steps.iter().enumerate().map(|(idx, (route, title))| {
            HtmlLi::new()
                .class("site-step-item")
                .child(
                    HtmlSpan::new()
                        .class("site-step-num")
                        .child(Html::text(&format!("{}.", idx + 1)))
                        .to_html(),
                )
                .child(link(route, "site-step", title))
                .to_html()
        });
        HtmlLi::new()
            .class("site-path")
            .child(
                HtmlH3::new()
                    .class("site-path-title")
                    .child(Html::text(&path.title))
                    .to_html(),
            )
            .child(text("site-path-text", &path.text))
            .child(HtmlOl::new().class("site-steps").children(steps).to_html())
            .to_html()
    });
    let mut article = HtmlArticle::new()
        .class("site-prose site-landing")
        .child(HtmlH1::new().child(Html::text(&section.title)).to_html())
        .child(text("site-lead", &section.lede))
        .child(
            HtmlDiv::new()
                .class("site-actions")
                .child(link(
                    &first.route,
                    "site-button site-button-primary",
                    &format!("从第 1 篇开始：{}", first.title),
                ))
                .to_html(),
        );
    if !section.paths.is_empty() {
        article = article.child(
            HtmlSection::new()
                .class("site-landing-block")
                .child(HtmlH2::new().child(Html::text("推荐学习路线")).to_html())
                .child(
                    HtmlUl::new()
                        .class("site-path-list")
                        .children(paths)
                        .to_html(),
                )
                .to_html(),
        );
    }
    let numbered = section.key == "tutorial";
    let mut step = 0usize;
    let groups: Vec<Html> = library
        .tree(section)
        .map(|(title, docs)| group(title, docs, numbered, &mut step))
        .collect();
    article
        .child(
            HtmlH2::new()
                .child(Html::text(&format!(
                    "全部{}目录（按阅读顺序）",
                    section.title
                )))
                .to_html(),
        )
        .children(groups)
        .to_html()
}

fn group(title: &str, docs: &[Doc], numbered: bool, step: &mut usize) -> Html {
    let rows: Vec<Html> = docs
        .iter()
        .filter(|doc| !doc.is_part())
        .map(|doc| {
            let head = if numbered {
                *step += 1;
                HtmlDiv::new()
                    .class("site-lesson-head")
                    .child(
                        HtmlSpan::new()
                            .class("site-lesson-num")
                            .child(Html::text(&format!("{step:02}")))
                            .to_html(),
                    )
                    .child(link(&doc.route, "site-lesson-title", &doc.title))
                    .to_html()
            } else {
                link(&doc.route, "site-lesson-title", &doc.title)
            };
            let mut body = HtmlDiv::new().class("site-lesson-body").child(head);
            let summary = doc.blurb();
            if !summary.is_empty() {
                body = body.child(text("site-lesson-summary", &summary));
            }
            if !doc.outcome.is_empty() {
                let label = HtmlSpan::new()
                    .class("site-lesson-label")
                    .child(Html::text("本篇产出"))
                    .to_html();
                body = body.child(
                    HtmlP::new()
                        .class("site-lesson-outcome")
                        .child(label)
                        .child(Html::text(&doc.outcome))
                        .to_html(),
                );
            }
            HtmlLi::new()
                .class("site-lesson")
                .child(body.to_html())
                .to_html()
        })
        .collect();
    HtmlSection::new()
        .class("site-landing-block")
        .child(
            HtmlH3::new()
                .class("site-group-title")
                .child(Html::text(title))
                .to_html(),
        )
        .child(HtmlOl::new().class("site-lessons").children(rows).to_html())
        .to_html()
}
