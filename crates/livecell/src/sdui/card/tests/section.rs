use crate::sdui::card::CardSection;
use crate::sdui::{Schema, SchemaNode, TextInput};

#[test]
fn card_section_renders_schema_and_children() {
    let html = crate::sdui::strip_kx_anchors(
        &CardSection::make()
            .schema(Schema::new().component(TextInput::make("note")))
            .child(SchemaNode::raw_html("tail"))
            .render_to_string(),
    );
    assert!(
        html.starts_with("<div class=\"kxed-card-section\">"),
        "{html}"
    );
    assert!(html.contains("name=\"note\""), "{html}");
    assert!(html.contains("tail"), "{html}");
}

#[test]
fn card_section_divided_and_inherit_padding_toggle_classes() {
    let plain = CardSection::make().render_to_string();
    assert!(!plain.contains("kxed-card-section-divided"), "{plain}");
    assert!(!plain.contains("kxed-card-section-padded"), "{plain}");
    let styled = CardSection::make()
        .divided()
        .inherit_padding()
        .render_to_string();
    assert!(styled.contains("kxed-card-section-divided"), "{styled}");
    assert!(styled.contains("kxed-card-section-padded"), "{styled}");
}
