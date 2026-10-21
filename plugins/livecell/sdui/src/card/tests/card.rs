use super::attribute;
use crate::card::Card;
use crate::{Button, Html, Schema, TextInput};

#[test]
fn card_renders_header_body_and_footer() {
    let html = Card::make()
        .title("Order #42")
        .extra(Html::text("View all"))
        .schema(Schema::new().component(TextInput::make("note")))
        .footer(Schema::new().component(Button::make("Save").action("save")))
        .render()
        .into_string();
    assert!(html.starts_with("<div class=\"kxed-card\">"), "{html}");
    assert!(html.contains("<div class=\"kxed-card-header\">"), "{html}");
    assert!(
        html.contains("<h3 class=\"kxed-card-title\" title=\"Order #42\">Order #42</h3>"),
        "{html}"
    );
    assert!(
        html.contains("<div class=\"kxed-card-extra\">View all</div>"),
        "{html}"
    );
    assert!(html.contains("name=\"note\""), "{html}");
    assert!(html.contains("<div class=\"kxed-card-footer\">"), "{html}");
    assert!(html.contains("data-livecell-click=\"save\""), "{html}");
}

#[test]
fn card_title_and_extra_text_are_escaped() {
    let html = Card::make()
        .title("<script>alert(1)</script>")
        .render()
        .into_string();
    assert!(!html.contains("<script>"), "{html}");
    assert!(
        html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"),
        "{html}"
    );
}

#[test]
fn card_cover_renders_before_header_and_body() {
    let html = Card::make()
        .cover(Html::text("cover"))
        .title("Title")
        .render()
        .into_string();
    let cover_at = html.find("kxed-card-cover").expect("cover class present");
    let header_at = html.find("kxed-card-header").expect("header class present");
    assert!(cover_at < header_at, "{html}");
}

#[test]
fn card_loading_shows_skeleton_instead_of_schema() {
    let html = Card::make()
        .schema(Schema::new().component(TextInput::make("note")))
        .loading(true)
        .render()
        .into_string();
    assert_eq!(attribute(&html, "aria-busy"), Some("true"), "{html}");
    assert!(html.contains("kxed-skeleton"), "{html}");
    assert!(!html.contains("name=\"note\""), "{html}");
}

#[test]
fn card_bordered_and_hoverable_toggle_classes() {
    let plain = Card::make().render().into_string();
    assert!(!plain.contains("kxed-card-bordered"), "{plain}");
    assert!(!plain.contains("kxed-card-hoverable"), "{plain}");
    let styled = Card::make().bordered().hoverable().render().into_string();
    assert!(styled.contains("kxed-card-bordered"), "{styled}");
    assert!(styled.contains("kxed-card-hoverable"), "{styled}");
}

/// 档位只写在卡片根上，头部与正文不带属性，正文里的字段不继承；md 不写属性。
#[test]
fn card_size_marks_the_root_only() {
    let card = |size: crate::Size| {
        Card::make()
            .title("Disk")
            .schema(Schema::new().component(TextInput::make("note")))
            .size(size)
            .render()
            .into_string()
    };
    let small = card(crate::Size::Sm);
    assert!(
        small.starts_with("<div class=\"kxed-card\" data-kxed-size=\"sm\">"),
        "{small}"
    );
    assert_eq!(small.matches("data-kxed-size").count(), 1, "{small}");
    assert!(
        small.contains("<div class=\"kxed-card-header\">"),
        "{small}"
    );
    assert!(small.contains("<div class=\"kxed-card-body\">"), "{small}");
    let large = card(crate::Size::Lg);
    assert!(large.contains("data-kxed-size=\"lg\""), "{large}");
    let md = card(crate::Size::Md);
    assert!(!md.contains("data-kxed-size"), "{md}");
}

#[test]
fn card_without_title_or_extra_skips_header() {
    let html = Card::make()
        .child(Html::text("body"))
        .render()
        .into_string();
    assert!(!html.contains("kxed-card-header"), "{html}");
    assert!(html.contains("body"), "{html}");
}
