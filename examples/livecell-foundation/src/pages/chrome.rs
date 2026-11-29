//! Foundation 体验站共用的顶部导航条：串联所有独立演示页面，保持各页面体验统一且不引入额外菜单面板干扰 E2E 回归。

use kxed::plugins::livecell::elements::{HtmlA, HtmlDiv, HtmlImg, HtmlNav, HtmlSpan, ToHtml};
use kxed::plugins::livecell::sdui::Html;

const LINKS: [(&str, &str); 7] = [
    ("Form & Upload", "/"),
    ("Panel", "/panel"),
    ("Order detail", "/detail"),
    ("Users", "/users"),
    ("Components", "/components"),
    ("Overlays", "/overlays"),
    ("Editors", "/editors"),
];

pub fn nav_bar(current: &str) -> Html {
    let brand = HtmlA::new()
        .class("foundation-nav-brand")
        .href("/")
        .data("livecell-navigate", "")
        .child(
            HtmlImg::new()
                .src(crate::brand::LOGO_MARK)
                .alt("")
                .aria("hidden", "true")
                .to_html(),
        )
        .child(
            HtmlSpan::new()
                .child(Html::text("Livecell Foundation"))
                .to_html(),
        )
        .to_html();
    let links = LINKS.into_iter().map(|(label, href)| {
        let mut a = HtmlA::new()
            .class("foundation-nav-link")
            .href(href)
            .data("livecell-navigate", "")
            .child(Html::text(label));
        if href == current {
            a = a.aria("current", "page");
        }
        a.to_html()
    });
    let gallery = HtmlA::new()
        .class("foundation-nav-link")
        .href("https://kxed.dev/components")
        .attr("rel", "noopener")
        .child(Html::text("Full Gallery ->"))
        .to_html();
    HtmlNav::new()
        .class("foundation-nav")
        .aria("label", "Foundation pages")
        .child(brand)
        .child(
            HtmlDiv::new()
                .class("foundation-nav-links")
                .children(links)
                .to_html(),
        )
        .child(
            HtmlDiv::new()
                .class("foundation-nav-end")
                .child(gallery)
                .to_html(),
        )
        .to_html()
}
