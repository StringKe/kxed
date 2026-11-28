//! 桌面端右栏滚动目录（scrollspy）与窄屏可展开本页目录。

use crate::layout::icons;
use crate::library::{outline, TocEntry};
use kxed::plugins::livecell::elements::{
    HtmlA, HtmlButton, HtmlDiv, HtmlLi, HtmlNav, HtmlP, HtmlSpan, HtmlUl, ToHtml,
};
use kxed::plugins::livecell::sdui::Html;

pub fn toc(entries: &[TocEntry]) -> Html {
    let mut seen_top = false;
    let items = outline(entries).into_iter().map(|entry| {
        let nested = entry.level > 2 && seen_top;
        seen_top |= !nested;
        HtmlLi::new()
            .child(
                HtmlA::new()
                    .class("site-toc-link")
                    .href(format!("#{}", entry.id))
                    .attr("data-site-toc-target", entry.id.clone())
                    .attr("data-depth", if nested { "1" } else { "0" })
                    .child(Html::text(&entry.text))
                    .to_html(),
            )
            .to_html()
    });
    let items: Vec<Html> = items.collect();
    if items.is_empty() {
        return Html::default();
    }
    HtmlDiv::new()
        .class("site-toc-inner")
        .child(
            HtmlP::new()
                .class("site-toc-title")
                .child(Html::text("本页目录"))
                .to_html(),
        )
        .child(
            HtmlNav::new()
                .class("site-toc-nav")
                .aria("label", "本页目录")
                .child(
                    HtmlUl::new()
                        .class("site-toc-list")
                        .children(items)
                        .to_html(),
                )
                .to_html(),
        )
        .to_html()
}

pub fn mobile_toc(entries: &[TocEntry]) -> Html {
    if entries.is_empty() {
        return Html::default();
    }
    let items = outline(entries).into_iter().map(|entry| {
        let cls = if entry.level > 2 {
            "site-toc-mobile-item site-toc-mobile-nested"
        } else {
            "site-toc-mobile-item"
        };
        let link = HtmlA::new()
            .class("site-toc-mobile-link")
            .href(format!("#{}", entry.id))
            .attr("data-site-toc-target", entry.id.clone())
            .attr("x-on:click", "close()")
            .child(Html::text(&entry.text))
            .to_html();
        HtmlLi::new().class(cls).child(link).to_html()
    });
    HtmlNav::new()
        .class("site-toc-mobile")
        .aria("label", "本页目录")
        .attr("x-data", "siteMobileToc")
        .child(
            HtmlButton::new()
                .r#type("button")
                .class("site-toc-mobile-toggle")
                .attr("x-on:click", "toggle()")
                .aria("expanded", "false")
                .attr("x-bind:aria-expanded", "expanded()")
                .aria("controls", "site-toc-mobile-list")
                .child(
                    HtmlSpan::new()
                        .class("site-toc-mobile-label")
                        .child(Html::text("本页目录"))
                        .to_html(),
                )
                .child(
                    HtmlSpan::new()
                        .class("site-toc-mobile-current")
                        .data("site-toc-current", "")
                        .to_html(),
                )
                .child(
                    HtmlSpan::new()
                        .class("site-toc-mobile-chevron")
                        .aria("hidden", "true")
                        .child(Html::dangerously_from_raw(icons::CHEVRON_DOWN))
                        .to_html(),
                )
                .to_html(),
        )
        .child(
            HtmlUl::new()
                .id("site-toc-mobile-list")
                .class("site-toc-mobile-list")
                .attr("x-show", "open")
                .attr("x-cloak", "")
                .attr("x-transition:enter", "kxed-motion-slide-enter")
                .attr("x-transition:leave", "kxed-motion-slide-leave")
                .children(items)
                .to_html(),
        )
        .to_html()
}
