use crate::sdui::media::{Image, ImageFit};
use crate::sdui::Html;

#[test]
fn image_renders_frame_and_img_with_required_alt() {
    let html = Image::make("https://example.com/cat.png", "A sleeping cat")
        .render()
        .into_string();
    assert!(html.starts_with("<span class=\"kxed-image\""), "{html}");
    assert!(html.contains("role=\"img\""), "{html}");
    assert!(html.contains("aria-label=\"A sleeping cat\""), "{html}");
    assert!(html.contains("class=\"kxed-image-img\""), "{html}");
    assert!(
        html.contains("src=\"https://example.com/cat.png\""),
        "{html}"
    );
    assert!(html.contains("alt=\"\""), "{html}");
    assert!(html.contains("loading=\"lazy\""), "{html}");
    assert!(html.contains("style=\"object-fit:cover\""), "{html}");
    assert!(html.contains("data-livecell-hide-broken"), "{html}");
    assert!(!html.contains("onerror"), "{html}");
}

#[test]
fn image_fit_size_and_radius_are_written_into_style() {
    let html = Image::make("https://example.com/cat.png", "Cat")
        .fit(ImageFit::Contain)
        .dimensions(200, 100)
        .radius("0.5rem")
        .render()
        .into_string();
    assert!(
        html.contains("style=\"border-radius:0.5rem;width:200px;height:100px\""),
        "{html}"
    );
    assert!(html.contains("style=\"object-fit:contain\""), "{html}");
    assert!(html.contains("width=\"200\""), "{html}");
    assert!(html.contains("height=\"100\""), "{html}");
}

#[test]
fn image_radius_rejects_unsafe_values_and_shortcuts_are_trusted() {
    let hacked = Image::make("a", "a")
        .radius("0;position:fixed")
        .render()
        .into_string();
    assert!(hacked.contains("border-radius:0\""), "{hacked}");
    assert!(!hacked.contains("position:fixed"), "{hacked}");
    let rounded = Image::make("a", "a").rounded().render().into_string();
    assert!(
        rounded.contains("border-radius:var(--kxed-radius)"),
        "{rounded}"
    );
    let circle = Image::make("a", "a").circle().render().into_string();
    assert!(
        circle.contains("border-radius:var(--kxed-radius-pill)"),
        "{circle}"
    );
}

#[test]
fn image_without_safe_src_renders_default_fallback_glyph() {
    let html = Image::make("javascript:alert(1)", "Broken")
        .render()
        .into_string();
    assert!(!html.contains("<img"), "{html}");
    assert!(!html.contains("javascript:"), "{html}");
    assert!(html.contains("<svg"), "{html}");
    assert!(html.contains("aria-label=\"Broken\""), "{html}");
}

#[test]
fn image_custom_fallback_overrides_default_glyph() {
    let html = Image::make("", "Missing")
        .fallback(Html::text("no photo"))
        .render()
        .into_string();
    assert!(!html.contains("<img"), "{html}");
    assert!(!html.contains("<svg"), "{html}");
    assert!(html.contains("no photo"), "{html}");
}

#[test]
fn image_caption_wraps_output_in_a_figure() {
    let html = Image::make("a", "a")
        .caption("A caption <with> text")
        .render()
        .into_string();
    assert!(
        html.starts_with("<figure class=\"kxed-image-figure\">"),
        "{html}"
    );
    assert!(
        html.contains(
            "<figcaption class=\"kxed-image-caption\">A caption &lt;with&gt; text</figcaption>"
        ),
        "{html}"
    );
}
