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

#[test]
fn card_section_supports_visibility_condition_span_and_columns() {
    assert_eq!(CardSection::make().hidden().render_to_string(), "");
    let section = CardSection::make()
        .columns(2u8)
        .column_span_full()
        .visible_when(crate::sdui::Condition::field("show_sec").checked())
        .child(TextInput::make("sec_field").required());
    let html = section.render_to_string();
    assert!(html.contains("kxed-card-section kxed-grid"), "{html}");
    assert!(html.contains("--kxed-cols:2"), "{html}");
    assert!(html.contains("--kxed-span-full:1 / -1"), "{html}");
    assert!(html.contains("x-show=\""), "{html}");
    assert!(html.contains("display:none"), "{html}");
    let schema = Schema::new().component(section);
    assert!(
        crate::sdui::Validator::from_schema(schema)
            .run(&serde_json::json!({"show_sec": false, "sec_field": ""}))
            .is_empty()
    );
}
