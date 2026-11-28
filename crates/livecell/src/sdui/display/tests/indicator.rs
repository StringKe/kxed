use super::attribute;
use crate::sdui::display::{Indicator, IndicatorPosition};
use crate::sdui::schema::Color;
use crate::sdui::Html;

#[test]
fn dot_indicator_wraps_content_and_carries_no_visible_text() {
    let html = Indicator::make(Html::text("Inbox"))
        .color(Color::Danger)
        .render()
        .into_string();
    assert!(
        html.starts_with("<span class=\"kxed-indicator\">Inbox"),
        "{html}"
    );
    assert!(html.contains("kxed-indicator-badge kxed-color-danger kxed-indicator-dot"));
    assert_eq!(attribute(&html, "data-placement"), Some("top-end"));
    assert_eq!(attribute(&html, "aria-hidden"), Some("true"));
}

#[test]
fn numeric_indicator_caps_at_max_and_hides_on_zero_unless_shown() {
    let over = Indicator::make(Html::text("Bell"))
        .value(150u64)
        .max(99)
        .render()
        .into_string();
    assert!(over.contains(">99+</span>"));

    let zero_hidden = Indicator::make(Html::text("Bell"))
        .value(0u64)
        .render()
        .into_string();
    assert_eq!(zero_hidden, "<span class=\"kxed-indicator\">Bell</span>");

    let zero_shown = Indicator::make(Html::text("Bell"))
        .value(0u64)
        .with_zero()
        .render()
        .into_string();
    assert!(zero_shown.contains(">0</span>"));
}

#[test]
fn accessible_label_is_screen_reader_only_and_escaped() {
    let html = Indicator::make(Html::text("Bell"))
        .value(3u64)
        .label("3 <unread>")
        .position(IndicatorPosition::BottomStart)
        .render()
        .into_string();
    assert!(html.contains("kxed-sr-only"));
    assert!(html.contains("3 &lt;unread&gt;"));
    assert_eq!(attribute(&html, "data-placement"), Some("bottom-start"));
}
