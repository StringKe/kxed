use super::attribute;
use crate::sdui::display::{Indicator, IndicatorPosition};
use crate::sdui::schema::{Color, SchemaNode};

#[test]
fn dot_indicator_wraps_content_and_carries_no_visible_text() {
    let html = Indicator::make(SchemaNode::view("Inbox"))
        .color(Color::Danger)
        .render_to_string();
    assert!(
        html.starts_with("<span class=\"kxed-indicator\"><!--kx:t-->Inbox<!--/kx:t-->"),
        "{html}"
    );
    assert!(html.contains("kxed-indicator-badge kxed-color-danger kxed-indicator-dot"));
    assert_eq!(attribute(&html, "data-placement"), Some("top-end"));
    assert_eq!(attribute(&html, "aria-hidden"), Some("true"));
}

#[test]
fn numeric_indicator_caps_at_max_and_shows_zero_unless_hidden() {
    let over = Indicator::make(SchemaNode::view("Bell"))
        .value(150u64)
        .max(99)
        .render_to_string();
    assert!(over.contains("<!--kx:t-->99+<!--/kx:t--></span>"), "{over}");
    assert_eq!(attribute(&over, "aria-hidden"), None, "{over}");

    let zero_hidden = Indicator::make(SchemaNode::view("Bell"))
        .value(0u64)
        .without_zero()
        .render_to_string();
    assert!(
        zero_hidden.starts_with("<span class=\"kxed-indicator\"><!--kx:t-->Bell<!--/kx:t-->"),
        "{zero_hidden}"
    );
    assert!(
        !zero_hidden.contains("kxed-indicator-badge"),
        "{zero_hidden}"
    );

    let zero_shown = Indicator::make(SchemaNode::view("Bell"))
        .value(0u64)
        .render_to_string();
    assert!(
        zero_shown.contains("<!--kx:t-->0<!--/kx:t--></span>"),
        "{zero_shown}"
    );
}

#[test]
fn accessible_label_is_screen_reader_only_and_escaped() {
    let html = Indicator::make(SchemaNode::view("Bell"))
        .value(3u64)
        .label("3 <unread>")
        .position(IndicatorPosition::BottomStart)
        .render_to_string();
    assert!(html.contains("kxed-sr-only"));
    assert!(html.contains("3 &lt;unread&gt;"));
    assert_eq!(attribute(&html, "aria-hidden"), Some("true"), "{html}");
    assert_eq!(attribute(&html, "data-placement"), Some("bottom-start"));
}
