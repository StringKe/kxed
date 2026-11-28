use super::{shell, version_badge, Place, Shell};
use crate::meta::PageMeta;
use kxed::plugins::livecell::sdui::{Html, RenderCtx};

#[test]
fn header_version_pill_reads_cargo_pkg_version_and_preserves_alpha_prerelease_tag() {
    assert_eq!(version_badge("0.0.1-alpha"), "v0.0.1-alpha");
    assert_eq!(version_badge("0.0.2-alpha"), "v0.0.2-alpha");

    let site = crate::checked_in_site();
    let search = site.search();
    let rendered = shell(
        &RenderCtx::new("test", 0),
        Shell {
            library: &site.library,
            place: Place::Home,
            meta: PageMeta::new("/", "test"),
            search: &search,
            sidebar: None,
            main: Html::text("body"),
            toc: &[],
        },
    )
    .into_string();
    let expected = format!(
        "<span class=\"site-version-pill\">{}</span>",
        version_badge(env!("CARGO_PKG_VERSION"))
    );
    assert!(
        rendered.contains(&expected),
        "missing {expected} in {rendered}"
    );
}
