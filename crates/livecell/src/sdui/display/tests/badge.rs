use super::attribute;
use crate::sdui::display::{Badge, BadgeVariant};
use crate::sdui::schema::{ClosureCtx, Color, Size};

#[test]
fn badge_carries_semantic_color_variant_and_size() {
    let html = Badge::make("Active")
        .color(Color::Success)
        .variant(BadgeVariant::Filled)
        .size(Size::Xs)
        .render_to_string();
    assert!(
        html.starts_with("<span class=\"kxed-badge kxed-color-success\""),
        "{html}"
    );
    assert_eq!(attribute(&html, "data-variant"), Some("filled"));
    assert_eq!(attribute(&html, "data-kxed-size"), Some("xs"));
    assert!(
        html.ends_with("<!--kx:t-->Active<!--/kx:t--></span>"),
        "{html}"
    );
}

#[test]
fn badge_writes_every_size_tier_and_defaults_to_md() {
    let size = |size| {
        let html = Badge::make("New").size(size).render_to_string();
        assert_eq!(attribute(&html, "data-size"), None, "{html}");
        attribute(&html, "data-kxed-size").map(str::to_string)
    };
    assert_eq!(size(Size::Xs).as_deref(), Some("xs"));
    assert_eq!(size(Size::Sm).as_deref(), Some("sm"));
    assert_eq!(size(Size::Md).as_deref(), Some("md"));
    assert_eq!(size(Size::Lg).as_deref(), Some("lg"));
    let default = Badge::make("New").render_to_string();
    assert_eq!(attribute(&default, "data-kxed-size"), Some("md"));
}

#[test]
fn dot_variant_prefixes_a_hidden_marker_and_escapes_content() {
    let html = Badge::make("<b>Live</b>").dot().render_to_string();
    assert_eq!(attribute(&html, "data-variant"), Some("dot"));
    assert!(html.contains("<span class=\"kxed-badge-dot\" aria-hidden=\"true\"></span>"));
    assert!(html.contains("&lt;b&gt;Live&lt;/b&gt;"));
    assert!(!html.contains("<b>Live</b>"));
}

#[test]
fn pulse_enables_dot_variant_and_pulse_class() {
    let html = Badge::make("Syncing")
        .color(Color::Info)
        .pulse()
        .render_to_string();
    assert_eq!(
        attribute(&html, "class"),
        Some("kxed-badge kxed-color-info kxed-badge-pulse")
    );
    assert_eq!(attribute(&html, "data-variant"), Some("dot"));
    assert!(html.contains("<span class=\"kxed-badge-dot\" aria-hidden=\"true\"></span>"));
}

#[test]
fn pulse_if_false_keeps_original_variant_without_pulse_class() {
    let html = Badge::make("Idle").pulse_if(false).render_to_string();
    assert_eq!(
        attribute(&html, "class"),
        Some("kxed-badge kxed-color-primary")
    );
    assert_eq!(attribute(&html, "data-variant"), Some("light"));
    assert!(!html.contains("kxed-badge-pulse"));
    assert!(!html.contains("kxed-badge-dot"));

    let dot_only = Badge::make("Idle").dot().pulse_if(false).render_to_string();
    assert_eq!(
        attribute(&dot_only, "class"),
        Some("kxed-badge kxed-color-primary")
    );
    assert_eq!(attribute(&dot_only, "data-variant"), Some("dot"));
    assert!(dot_only.contains("kxed-badge-dot"));
    assert!(!dot_only.contains("kxed-badge-pulse"));
}

#[test]
fn pulse_if_accepts_closure() {
    let active = Badge::make("Live")
        .pulse_if(|_: &ClosureCtx<'_>| true)
        .render_to_string();
    assert_eq!(attribute(&active, "data-variant"), Some("dot"));
    assert!(active.contains("kxed-badge-pulse"));

    let inactive = Badge::make("Live")
        .pulse_if(|_: &ClosureCtx<'_>| false)
        .render_to_string();
    assert_eq!(attribute(&inactive, "data-variant"), Some("light"));
    assert!(!inactive.contains("kxed-badge-pulse"));
}
