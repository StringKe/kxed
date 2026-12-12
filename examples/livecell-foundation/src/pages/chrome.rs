//! Foundation 体验站共用的顶部导航条：串联所有独立演示页面，保持各页面体验统一且不引入额外菜单面板干扰 E2E 回归。

use kxed::plugins::livecell::sdui::{RenderSink, RenderSsr as _};
use kxed::view::view;

const LINKS: [(&str, &str); 7] = [
    ("Form & Upload", "/"),
    ("Panel", "/panel"),
    ("Order detail", "/detail"),
    ("Users", "/users"),
    ("Components", "/components"),
    ("Overlays", "/overlays"),
    ("Editors", "/editors"),
];

pub fn nav_bar(current: &str, sink: &mut RenderSink<'_>) {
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
    .render_to(sink);
}
