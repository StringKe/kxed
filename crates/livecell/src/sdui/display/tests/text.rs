use crate::sdui::display::{TextBlock, TextWeight};
use crate::sdui::schema::Size;

fn html(text: TextBlock) -> String {
    crate::sdui::strip_kx_anchors(&text.render_to_string())
}

#[test]
fn text_block_defaults_to_a_paragraph_with_the_md_size() {
    let out = html(TextBlock::make("Hello"));
    assert!(
        out.starts_with("<p class=\"kxed-text\" data-kxed-size=\"md\""),
        "{out}"
    );
    assert!(out.contains(">Hello</p>"), "{out}");
    assert!(!out.contains("data-kxed-dimmed"), "{out}");
}

#[test]
fn text_block_span_dimmed_size_weight_and_truncate_write_their_attributes() {
    let out = html(
        TextBlock::make("Hi")
            .span()
            .dimmed()
            .size(Size::Xs)
            .weight(TextWeight::Bold)
            .truncate(),
    );
    assert!(out.starts_with("<span class=\"kxed-text\""), "{out}");
    for attr in [
        "data-kxed-size=\"xs\"",
        "data-kxed-weight=\"bold\"",
        "data-kxed-dimmed",
        "data-kxed-truncate",
    ] {
        assert!(out.contains(attr), "{attr} missing: {out}");
    }
}

#[test]
fn text_block_escapes_its_content() {
    let out = html(TextBlock::make("<b>&\"x\""));
    assert!(!out.contains("<b>"), "{out}");
    assert!(out.contains("&lt;b&gt;"), "{out}");
}
