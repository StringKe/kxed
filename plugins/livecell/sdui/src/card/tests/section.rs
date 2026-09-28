use crate::card::CardSection;
use crate::{Html, Schema, TextInput};

#[test]
fn card_section_renders_schema_and_children() {
    let html = CardSection::make()
        .schema(Schema::new().component(TextInput::make("note")))
        .child(Html::text("tail"))
        .render()
        .into_string();
    assert!(
        html.starts_with("<div class=\"kxed-card-section\">"),
        "{html}"
    );
    assert!(html.contains("name=\"note\""), "{html}");
    assert!(html.contains("tail"), "{html}");
}

#[test]
fn card_section_bordered_and_inherit_padding_toggle_classes() {
    let plain = CardSection::make().render().into_string();
    assert!(!plain.contains("kxed-card-section-bordered"), "{plain}");
    assert!(!plain.contains("kxed-card-section-inset"), "{plain}");
    let styled = CardSection::make()
        .bordered()
        .inherit_padding()
        .render()
        .into_string();
    assert!(styled.contains("kxed-card-section-bordered"), "{styled}");
    assert!(styled.contains("kxed-card-section-inset"), "{styled}");
}
