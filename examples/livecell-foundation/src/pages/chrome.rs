//! `/`、`/theme` 与 `/detail` 共用的顶部导航条，链接 `LINKS` 列出的演示页面；不引入额外菜单面板，避免干扰 E2E 回归。

use kxed::view::{View, view};

const LINKS: [(&str, &str); 8] = [
    ("Form & Upload", "/"),
    ("Theme", "/theme"),
    ("Panel", "/panel"),
    ("Order detail", "/detail"),
    ("Users", "/users"),
    ("Components", "/components"),
    ("Overlays", "/overlays"),
    ("Editors", "/editors"),
];

pub fn nav_bar(current: &str) -> impl View + '_ {
    let logo = crate::brand::LOGO_MARK;
    view! {
        <nav class="foundation-nav" aria-label="Foundation pages">
            <a class="foundation-nav-brand" href="/" data-livecell-navigate="">
                <img src={logo} alt="" aria-hidden="true">
                <span>"Livecell Foundation"</span>
            </a>
            <div class="foundation-nav-links">
                @for (label, href) in LINKS key=href {
                    @if href == current {
                        <a class="foundation-nav-link" href={href} data-livecell-navigate="" aria-current="page">{label}</a>
                    } else {
                        <a class="foundation-nav-link" href={href} data-livecell-navigate="">{label}</a>
                    }
                }
            </div>
            <div class="foundation-nav-end">
                <a class="foundation-nav-link" href="https://kxed.dev/components" rel="noopener">"Full Gallery ->"</a>
            </div>
        </nav>
    }
}
