use crate::sdui::feedback::Alert;
use crate::sdui::media::{Image, ImageFit};
use crate::sdui::schema::SchemaNode;

#[test]
fn image_renders_frame_and_img_with_required_alt() {
    let html = Image::make("https://example.com/cat.png", "A sleeping cat").render_to_string();
    assert!(html.starts_with("<span class=\"kxed-image\""), "{html}");
    assert!(!html.contains("data-kxed-sized"), "{html}");
    assert!(!html.contains("aspect-ratio:"), "{html}");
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

    let decorative = Image::make("https://example.com/bg.png", "").render_to_string();
    assert!(decorative.contains("aria-hidden=\"true\""), "{decorative}");
    assert!(!decorative.contains("role=\"img\""), "{decorative}");
    assert!(!decorative.contains("aria-label="), "{decorative}");
}

#[test]
fn image_fit_size_and_radius_are_written_into_style() {
    let html = Image::make("https://example.com/cat.png", "Cat")
        .fit(ImageFit::Contain)
        .dimensions(200, 100)
        .radius("0.5rem")
        .render_to_string();
    assert!(
        html.contains(
            "style=\"border-radius:0.5rem;width:200px;max-height:100px;aspect-ratio:200/100\""
        ),
        "{html}"
    );
    assert!(html.contains("data-kxed-sized"), "{html}");
    assert!(html.contains("style=\"object-fit:contain\""), "{html}");
    assert!(html.contains("width=\"200\""), "{html}");
    assert!(html.contains("height=\"100\""), "{html}");
}

#[test]
fn image_zero_dimension_falls_back_to_explicit_px_without_invalid_aspect_ratio() {
    let html = Image::make("https://example.com/cat.png", "Zero")
        .dimensions(200, 0)
        .render_to_string();
    assert!(
        html.contains("style=\"border-radius:0;width:200px;height:0px\""),
        "{html}"
    );
    assert!(html.contains("data-kxed-sized"), "{html}");
    assert!(!html.contains("aspect-ratio:"), "{html}");
}

#[test]
fn image_all_fit_modes_emit_matching_object_fit() {
    for (fit, expected) in [
        (ImageFit::Cover, "object-fit:cover"),
        (ImageFit::Contain, "object-fit:contain"),
        (ImageFit::Fill, "object-fit:fill"),
        (ImageFit::None, "object-fit:none"),
        (ImageFit::ScaleDown, "object-fit:scale-down"),
    ] {
        let html = Image::make("https://example.com/cat.png", "Cat")
            .dimensions(224, 168)
            .fit(fit)
            .render_to_string();
        assert!(html.contains(&format!("style=\"{expected}\"")), "{html}");
        assert!(html.contains("aspect-ratio:224/168"), "{html}");
    }
}

#[test]
fn image_contain_with_caption_and_alert_fallback_keeps_sized_frame() {
    let html = crate::sdui::strip_kx_anchors(
        &Image::make("https://example.com/tall.png", "Tall poster")
            .dimensions(224, 168)
            .fit(ImageFit::Contain)
            .caption("Poster caption")
            .fallback(Alert::warning("Failed to load"))
            .render_to_string(),
    );
    assert!(
        html.contains("<figure class=\"kxed-image-figure\">"),
        "{html}"
    );
    assert!(html.contains("data-kxed-sized"), "{html}");
    assert!(
        html.contains("width:224px;max-height:168px;aspect-ratio:224/168"),
        "{html}"
    );
    assert!(html.contains("style=\"object-fit:contain\""), "{html}");
    assert!(html.contains("Failed to load"), "{html}");
    assert!(html.contains("Poster caption"), "{html}");
}

#[test]
fn image_radius_rejects_unsafe_values_and_shortcuts_are_trusted() {
    let hacked = Image::make("a", "a")
        .radius("0;position:fixed")
        .render_to_string();
    assert!(hacked.contains("border-radius:0\""), "{hacked}");
    assert!(!hacked.contains("position:fixed"), "{hacked}");
    let rounded = Image::make("a", "a").rounded().render_to_string();
    assert!(
        rounded.contains("border-radius:var(--kxed-radius)"),
        "{rounded}"
    );
    let circle = Image::make("a", "a").circle().render_to_string();
    assert!(
        circle.contains("border-radius:var(--kxed-radius-pill)"),
        "{circle}"
    );
}

#[test]
fn image_without_safe_src_renders_default_fallback_glyph() {
    let html = Image::make("javascript:alert(1)", "Broken").render_to_string();
    assert!(!html.contains("<img"), "{html}");
    assert!(!html.contains("javascript:"), "{html}");
    assert!(html.contains("<svg"), "{html}");
    assert!(html.contains("aria-label=\"Broken\""), "{html}");
}

#[test]
fn image_allows_data_image_but_rejects_other_data_uris() {
    let svg = Image::make("data:image/svg+xml;base64,PHN2Zy8+", "Logo").render_to_string();
    assert!(svg.contains("<img"), "{svg}");
    assert!(
        svg.contains("src=\"data:image/svg+xml;base64,PHN2Zy8+\""),
        "{svg}"
    );
    for hostile in ["data:text/html;base64,PHNjcmlwdD4=", "data:image/", "data:"] {
        let html = Image::make(hostile, "x").render_to_string();
        assert!(!html.contains("<img"), "{hostile}: {html}");
    }
}

#[test]
fn image_custom_fallback_overrides_default_glyph() {
    let html = Image::make("", "Missing")
        .fallback(SchemaNode::view("no photo"))
        .render_to_string();
    assert!(!html.contains("<img"), "{html}");
    assert!(!html.contains("<svg"), "{html}");
    assert!(html.contains("no photo"), "{html}");
}

#[test]
fn image_caption_wraps_output_in_a_figure() {
    let html = crate::sdui::strip_kx_anchors(
        &Image::make("a", "a")
            .caption("A caption <with> text")
            .render_to_string(),
    );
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

#[test]
fn image_dimensions_preserve_frame_ratio_or_zero_fallback_across_fits() {
    for w in [0, 1, 224, u32::MAX] {
        for h in [0, 1, 168, 420] {
            for (fit, css) in [
                (ImageFit::Cover, "cover"),
                (ImageFit::Contain, "contain"),
                (ImageFit::Fill, "fill"),
                (ImageFit::None, "none"),
                (ImageFit::ScaleDown, "scale-down"),
            ] {
                let html = Image::make("art.png", "Art")
                    .dimensions(w, h)
                    .fit(fit)
                    .render_to_string();
                assert!(html.contains("data-kxed-sized"), "{html}");
                assert!(
                    html.contains(&format!("style=\"object-fit:{css}\"")),
                    "{html}"
                );
                assert!(html.contains(&format!("width=\"{w}\"")), "{html}");
                assert!(html.contains(&format!("height=\"{h}\"")), "{html}");
                let size = if w > 0 && h > 0 {
                    format!("width:{w}px;max-height:{h}px;aspect-ratio:{w}/{h}")
                } else {
                    format!("width:{w}px;height:{h}px")
                };
                assert!(html.contains(&size), "{html}");
                assert_eq!(html.contains("aspect-ratio:"), w > 0 && h > 0, "{html}");
            }
        }
    }
}
