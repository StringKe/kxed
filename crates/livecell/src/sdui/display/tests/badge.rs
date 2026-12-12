use super::attribute;
use crate::sdui::display::{Badge, BadgeVariant};
use crate::sdui::schema::{Color, Size};

#[test]
fn badge_carries_semantic_color_variant_and_size() {
    let html = Badge::make("Active")
        .color(Color::Success)
        .variant(BadgeVariant::Filled)
        .size(Size::Sm)
        .render_to_string();
    assert!(
        html.starts_with("<span class=\"kxed-badge kxed-color-success\""),
        "{html}"
    );
    assert_eq!(attribute(&html, "data-variant"), Some("filled"));
    assert_eq!(attribute(&html, "data-kxed-size"), Some("sm"));
    assert!(
        html.ends_with("<!--kx:t-->Active<!--/kx:t--></span>"),
        "{html}"
    );
}

#[test]
fn badge_sizes_follow_the_shared_size_attribute_and_md_writes_none() {
    let size = |size| {
        let html = Badge::make("New").size(size).render_to_string();
        assert_eq!(attribute(&html, "data-size"), None, "{html}");
        attribute(&html, "data-kxed-size").map(str::to_string)
    };
    assert_eq!(size(Size::Xs).as_deref(), Some("xs"));
    assert_eq!(size(Size::Sm).as_deref(), Some("sm"));
    assert_eq!(size(Size::Md), None);
    assert_eq!(size(Size::Lg).as_deref(), Some("lg"));
    let default = Badge::make("New").render_to_string();
    assert_eq!(attribute(&default, "data-kxed-size"), None);
}

#[test]
fn dot_variant_prefixes_a_hidden_marker_and_escapes_content() {
    let html = Badge::make("<b>Live</b>").dot().render_to_string();
    assert_eq!(attribute(&html, "data-variant"), Some("dot"));
    assert!(html.contains("<span class=\"kxed-badge-dot\" aria-hidden=\"true\"></span>"));
    assert!(html.contains("&lt;b&gt;Live&lt;/b&gt;"));
    assert!(!html.contains("<b>Live</b>"));
}
