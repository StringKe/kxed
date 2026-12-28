use super::attribute;
use crate::sdui::media::Avatar;
use crate::sdui::{Color, Size};

#[test]
fn avatar_with_image_renders_fallback_and_image() {
    let html = crate::sdui::strip_kx_anchors(
        &Avatar::make("Ada Lovelace")
            .src("https://example.com/ada.png")
            .render_to_string(),
    );
    assert!(html.starts_with("<span class=\"kxed-avatar"), "{html}");
    assert_eq!(attribute(&html, "role"), Some("img"));
    assert_eq!(attribute(&html, "aria-label"), Some("Ada Lovelace"));
    assert_eq!(attribute(&html, "data-kxed-size"), Some("md"));
    assert!(
        html.contains("<span class=\"kxed-avatar-fallback\" aria-hidden=\"true\">AL</span>"),
        "{html}"
    );
    assert!(html.contains("class=\"kxed-avatar-image\""), "{html}");
    assert!(
        html.contains("src=\"https://example.com/ada.png\""),
        "{html}"
    );
    assert_eq!(attribute(&html, "alt"), Some(""));
    assert!(html.contains("loading=\"lazy\""), "{html}");
    assert!(html.contains("data-livecell-hide-broken"), "{html}");
    assert!(!html.contains("onerror"), "{html}");
}

#[test]
fn avatar_without_src_only_renders_initials() {
    let html = Avatar::make("Grace").render_to_string();
    assert!(!html.contains("<img"), "{html}");
    assert!(html.contains("<!--kx:t-->G<!--/kx:t--></span>"), "{html}");
}

#[test]
fn avatar_rejects_javascript_url_and_falls_back_to_initials() {
    let html = Avatar::make("Eve")
        .src("javascript:alert(1)")
        .render_to_string();
    assert!(!html.contains("<img"), "{html}");
    assert!(!html.contains("javascript:"), "{html}");

    let data_img = Avatar::make("Eve")
        .src("data:image/png;base64,iVBORw0KGgo=")
        .render_to_string();
    assert!(data_img.contains("<img"), "{data_img}");
    assert!(
        data_img.contains("src=\"data:image/png;base64,iVBORw0KGgo=\""),
        "{data_img}"
    );
}

#[test]
fn avatar_name_is_escaped_in_label_and_initials() {
    let html = Avatar::make("<b>Bob</b>").render_to_string();
    assert!(!html.contains("<b>Bob</b>"), "{html}");
    assert!(
        html.contains("aria-label=\"&lt;b&gt;Bob&lt;/b&gt;\""),
        "{html}"
    );
}

#[test]
fn avatar_empty_name_falls_back_to_question_mark_and_gray() {
    let html = Avatar::make("").render_to_string();
    assert!(html.contains("<!--kx:t-->?<!--/kx:t--></span>"), "{html}");
    assert!(html.contains("kxed-color-gray"), "{html}");
}

#[test]
fn avatar_size_and_shape_toggle_attributes() {
    let large_square = Avatar::make("Ada")
        .size(Size::Lg)
        .square()
        .render_to_string();
    assert_eq!(attribute(&large_square, "data-kxed-size"), Some("lg"));
    assert!(
        large_square.contains("kxed-avatar-square"),
        "{large_square}"
    );
    let circle = Avatar::make("Ada").render_to_string();
    assert!(!circle.contains("kxed-avatar-square"), "{circle}");
}

#[test]
fn avatar_color_defaults_to_gray_and_is_overridable() {
    let first = Avatar::make("Repeatable Name").render_to_string();
    assert!(first.contains("kxed-color-gray"), "{first}");
    let overridden = Avatar::make("Repeatable Name")
        .color(Color::Danger)
        .render_to_string();
    assert!(overridden.contains("kxed-color-danger"), "{overridden}");
}
