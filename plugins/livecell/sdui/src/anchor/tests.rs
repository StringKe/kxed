//! Anchor 的合同验证。断言只看公开 API 渲染出的 HTML。

use super::{Anchor, AnchorDirection, AnchorLink, AnchorVariant};

fn attribute<'a>(html: &'a str, name: &str) -> Option<&'a str> {
    let marker = format!(" {name}=\"");
    let start = html.find(&marker)? + marker.len();
    html[start..].split('"').next()
}

fn guide() -> Anchor {
    Anchor::make("On this page").links([
        AnchorLink::new("intro", "Introduction"),
        AnchorLink::new("usage", "Usage").children([
            AnchorLink::new("install", "Install"),
            AnchorLink::new("configure", "Configure").child(AnchorLink::new("env", "Environment")),
        ]),
    ])
}

#[test]
fn nav_is_labelled_and_marked_for_the_browser_extension() {
    let html = guide().render().into_string();
    assert!(html.starts_with("<nav"), "{html}");
    assert_eq!(attribute(&html, "aria-label"), Some("On this page"));
    assert!(html.contains("data-livecell-anchor=\"\""), "{html}");
    assert!(
        html.contains("data-livecell-key=\"anchor:On_this_page\""),
        "{html}"
    );
    assert!(html.contains("role=\"list\""), "{html}");
    assert!(html.contains("href=\"#intro\""), "{html}");
    assert!(html.contains("data-kxed-anchor-target=\"intro\""), "{html}");
    assert!(!html.contains("aria-current"), "{html}");
    assert!(!html.contains("data-sticky"), "{html}");
}

#[test]
fn vertical_links_nest_lists_with_depth() {
    let html = guide().render().into_string();
    assert_eq!(html.matches("<ul").count(), 3, "{html}");
    assert_eq!(html.matches("<li").count(), 5, "{html}");
    assert_eq!(html.matches("data-depth=\"0\"").count(), 2, "{html}");
    assert_eq!(html.matches("data-depth=\"1\"").count(), 2, "{html}");
    assert_eq!(html.matches("data-depth=\"2\"").count(), 1, "{html}");
    let usage = html.find("href=\"#usage\"").unwrap();
    let install = html.find("href=\"#install\"").unwrap();
    assert!(usage < install, "{html}");
    assert!(
        html[usage..install].contains("<ul") && !html[usage..install].contains("</li>"),
        "children sit in a list inside their parent item: {html}"
    );
    assert!(html.contains("data-direction=\"vertical\""), "{html}");
}

#[test]
fn horizontal_direction_renders_top_level_links_only() {
    let html = guide()
        .direction(AnchorDirection::Horizontal)
        .render()
        .into_string();
    assert!(html.contains("data-direction=\"horizontal\""), "{html}");
    assert_eq!(html.matches("<li").count(), 2, "{html}");
    assert!(!html.contains("#install"), "{html}");
    assert_eq!(
        html,
        guide().horizontal().render().into_string(),
        "horizontal() is shorthand"
    );
}

#[test]
fn ids_are_fragment_encoded_and_titles_escaped() {
    let html = Anchor::make("Contents")
        .link(AnchorLink::new("a\"b<c%d", "<b>Bold</b> & more"))
        .link(AnchorLink::new("概述", "概述"))
        .render()
        .into_string();
    assert!(html.contains("href=\"#a%22b%3Cc%25d\""), "{html}");
    assert!(
        html.contains("data-kxed-anchor-target=\"a&quot;b&lt;c%d\""),
        "{html}"
    );
    assert!(!html.contains("<b>"), "{html}");
    assert!(
        html.contains("&lt;b&gt;Bold&lt;/b&gt; &amp; more"),
        "{html}"
    );
    assert!(html.contains("href=\"#%E6%A6%82%E8%BF%B0\""), "{html}");
    assert!(html.contains("data-kxed-anchor-target=\"概述\""), "{html}");
}

#[test]
fn invalid_ids_are_rejected_with_their_children() {
    let html = Anchor::make("Contents")
        .link(AnchorLink::new("", "Empty"))
        .link(AnchorLink::new("two words", "Spaced").child(AnchorLink::new("kept", "Orphan")))
        .link(AnchorLink::new("tab\there", "Tabbed"))
        .link(AnchorLink::new("ok", "Valid"))
        .render()
        .into_string();
    assert_eq!(html.matches("<li").count(), 1, "{html}");
    assert!(html.contains("href=\"#ok\""), "{html}");
    assert!(!html.contains("Orphan"), "{html}");
    let empty = Anchor::make("Contents")
        .link(AnchorLink::new(" ", "Blank"))
        .render();
    assert!(
        empty.__rendered().is_empty(),
        "no valid link renders nothing"
    );
}

#[test]
fn active_link_carries_aria_current_location() {
    let html = guide().active("install").render().into_string();
    assert_eq!(
        html.matches("aria-current=\"location\"").count(),
        1,
        "{html}"
    );
    let current = html.find("aria-current").unwrap();
    let link_start = html[..current].rfind("<a").unwrap();
    let link_end = current + html[current..].find('>').unwrap();
    assert!(
        html[link_start..link_end].contains("href=\"#install\""),
        "{html}"
    );
    let missing = guide().active("nowhere").render().into_string();
    assert!(!missing.contains("aria-current"), "{missing}");
}

#[test]
fn variant_offset_sticky_and_key_are_exposed() {
    let html = guide()
        .variant(AnchorVariant::Filled)
        .offset(64)
        .sticky()
        .key("docs-toc")
        .render()
        .into_string();
    assert!(html.contains("data-variant=\"filled\""), "{html}");
    assert!(html.contains("data-offset=\"64\""), "{html}");
    assert!(html.contains("--kxed-anchor-offset: 64px"), "{html}");
    assert!(html.contains("data-sticky=\"\""), "{html}");
    assert!(
        html.contains("data-livecell-key=\"anchor:docs-toc\""),
        "{html}"
    );
    let line = guide().render().into_string();
    assert!(line.contains("data-variant=\"line\""), "{line}");
    assert!(line.contains("data-offset=\"0\""), "{line}");
}
