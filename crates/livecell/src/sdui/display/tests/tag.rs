use crate::sdui::display::Tag;
use crate::sdui::schema::{Color, Size};
use serde_json::json;

#[test]
fn plain_tag_is_a_semantic_color_pill_without_a_close_button() {
    let html =
        crate::sdui::strip_kx_anchors(&Tag::make("Draft").color(Color::Gray).render_to_string());
    assert!(
        html.starts_with("<span class=\"kxed-tag kxed-color-gray\">Draft"),
        "{html}"
    );
    assert!(!html.contains("kxed-tag-close"), "{html}");
}

#[test]
fn tag_size_writes_the_shared_size_attribute_and_sm_writes_none() {
    let small =
        crate::sdui::strip_kx_anchors(&Tag::make("Draft").size(Size::Xs).render_to_string());
    assert!(
        small.starts_with("<span class=\"kxed-tag kxed-color-gray\" data-kxed-size=\"xs\">Draft"),
        "{small}"
    );
    let large = Tag::make("Draft").size(Size::Md).render_to_string();
    assert!(large.contains("data-kxed-size=\"md\""));
    let medium = Tag::make("Draft").size(Size::Sm).render_to_string();
    assert!(!medium.contains("data-kxed-size"));
}

#[test]
fn closable_tag_reports_its_action_and_arguments_and_escapes_text() {
    let html = Tag::make("<script>")
        .color(Color::Danger)
        .close_action("removeTag")
        .close_arguments([json!("draft")])
        .close_label("Remove draft")
        .render_to_string();
    assert!(html.contains("&lt;script&gt;"));
    assert!(!html.contains("<script>"));
    assert!(html.contains("data-livecell-click=\"removeTag\""));
    assert!(html.contains("data-livecell-params=\"[&quot;draft&quot;]\""));
    assert!(html.contains("aria-label=\"Remove draft\""));
    assert!(html.contains("class=\"kxed-close-button kxed-tag-close\""));
    // 独立 Tag 不在输入框里，移除键留在 Tab 序中。
    assert!(!html.contains("tabindex=\"-1\""), "{html}");
}

#[test]
fn default_closable_tag_includes_tag_text_in_close_aria_label() {
    let html = Tag::make("Urgent")
        .close_action("removeTag")
        .render_to_string();
    assert!(html.contains("aria-label=\"Remove tag: Urgent\""), "{html}");
}
