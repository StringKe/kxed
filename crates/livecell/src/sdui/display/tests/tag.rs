use crate::sdui::display::Tag;
use crate::sdui::schema::{Color, Size};
use serde_json::json;

#[test]
fn plain_tag_is_a_semantic_color_pill_without_a_close_button() {
    let html = Tag::make("Draft").color(Color::Gray).render().into_string();
    assert_eq!(
        html,
        "<span class=\"kxed-tag kxed-color-gray\">Draft</span>"
    );
}

#[test]
fn tag_size_writes_the_shared_size_attribute_and_md_writes_none() {
    let small = Tag::make("Draft").size(Size::Sm).render().into_string();
    assert_eq!(
        small,
        "<span class=\"kxed-tag kxed-color-gray\" data-kxed-size=\"sm\">Draft</span>"
    );
    let large = Tag::make("Draft").size(Size::Lg).render().into_string();
    assert!(large.contains("data-kxed-size=\"lg\""));
    let medium = Tag::make("Draft").size(Size::Md).render().into_string();
    assert!(!medium.contains("data-kxed-size"));
}

#[test]
fn closable_tag_reports_its_action_and_arguments_and_escapes_text() {
    let html = Tag::make("<script>")
        .color(Color::Danger)
        .close_action("removeTag")
        .close_arguments([json!("draft")])
        .close_label("Remove draft")
        .render()
        .into_string();
    assert!(html.contains("&lt;script&gt;"));
    assert!(!html.contains("<script>"));
    assert!(html.contains("data-livecell-click=\"removeTag\""));
    assert!(html.contains("data-livecell-params=\"[&quot;draft&quot;]\""));
    assert!(html.contains("aria-label=\"Remove draft\""));
    assert!(html.contains("class=\"kxed-tag-close\""));
}
