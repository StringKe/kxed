use super::attribute;
use crate::display::{Badge, BadgeVariant};
use crate::schema::{Color, Size};

#[test]
fn badge_carries_semantic_color_variant_and_size() {
    let html = Badge::make("Active")
        .color(Color::Success)
        .variant(BadgeVariant::Filled)
        .size(Size::Small)
        .render()
        .into_string();
    assert!(
        html.starts_with("<span class=\"kxed-badge kxed-color-success\""),
        "{html}"
    );
    assert_eq!(attribute(&html, "data-variant"), Some("filled"));
    assert_eq!(attribute(&html, "data-size"), Some("sm"));
    assert!(html.ends_with(">Active</span>"));
}

#[test]
fn dot_variant_prefixes_a_hidden_marker_and_escapes_content() {
    let html = Badge::make("<b>Live</b>").dot().render().into_string();
    assert_eq!(attribute(&html, "data-variant"), Some("dot"));
    assert!(html.contains("<span class=\"kxed-badge-dot\" aria-hidden=\"true\"></span>"));
    assert!(html.contains("&lt;b&gt;Live&lt;/b&gt;"));
    assert!(!html.contains("<b>Live</b>"));
}
