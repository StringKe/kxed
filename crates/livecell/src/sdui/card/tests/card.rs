use super::attribute;
use crate::sdui::card::Card;
use crate::sdui::{Button, PreEscaped, Schema, SchemaNode, TextInput};

#[test]
fn card_href_renders_an_anchor_and_unsafe_href_falls_back_to_div() {
    let html = Card::make().href("/orders/42").render_to_string();
    assert!(html.contains("<a "), "{html}");
    assert!(html.contains("href=\"/orders/42\""), "{html}");
    assert!(html.contains("</a>"), "{html}");
    let bad = Card::make().href("javascript:alert(1)").render_to_string();
    assert!(
        !bad.contains("<a ") && !bad.contains("javascript:"),
        "{bad}"
    );
    assert!(!Card::make().render_to_string().contains("<a "));
}

#[test]
fn card_renders_header_body_and_footer() {
    let html = crate::sdui::strip_kx_anchors(
        &Card::make()
            .title("Order #42")
            .extra(PreEscaped("View all".to_owned()))
            .schema(Schema::new().component(TextInput::make("note")))
            .footer(Schema::new().component(Button::make("Save").action("save")))
            .render_to_string(),
    );
    assert!(
        html.starts_with(
            "<div class=\"kxed-card\" data-kxed-size=\"md\" data-kxed-surface=\"auto\">"
        ),
        "{html}"
    );
    assert!(html.contains("<div class=\"kxed-card-header\">"), "{html}");
    assert!(
        html.contains("<h2 class=\"kxed-card-title\" title=\"Order #42\">Order #42</h2>"),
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
        .render_to_string();
    assert!(!html.contains("<script>"), "{html}");
    assert!(
        html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"),
        "{html}"
    );
}

#[test]
fn card_cover_renders_before_header_and_body() {
    let html = Card::make()
        .cover(PreEscaped("cover".to_owned()))
        .title("Title")
        .render_to_string();
    let cover_at = html.find("kxed-card-cover").expect("cover class present");
    let header_at = html.find("kxed-card-header").expect("header class present");
    assert!(cover_at < header_at, "{html}");
}

#[test]
fn card_loading_shows_skeleton_instead_of_schema() {
    let html = Card::make()
        .schema(Schema::new().component(TextInput::make("note")))
        .loading(true)
        .render_to_string();
    assert_eq!(attribute(&html, "aria-busy"), Some("true"), "{html}");
    assert!(html.contains("kxed-skeleton"), "{html}");
    assert!(!html.contains("name=\"note\""), "{html}");
}

#[test]
fn card_hoverable_toggles_its_class() {
    let plain = Card::make().render_to_string();
    assert!(!plain.contains("kxed-card-hoverable"), "{plain}");
    let styled = Card::make().hoverable().render_to_string();
    assert!(styled.contains("kxed-card-hoverable"), "{styled}");
}

/// 档位只写在卡片根上，头部与正文不带属性，正文里的字段不继承；md 不写属性。
#[test]
fn card_size_marks_the_root_only() {
    let card = |size: crate::sdui::Size| {
        Card::make()
            .title("Disk")
            .schema(Schema::new().component(TextInput::make("note")))
            .size(size)
            .render_to_string()
    };
    let small = crate::sdui::strip_kx_anchors(&card(crate::sdui::Size::Xs));
    assert!(
        small.starts_with(
            "<div class=\"kxed-card\" data-kxed-size=\"xs\" data-kxed-surface=\"auto\">"
        ),
        "{small}"
    );
    assert_eq!(small.matches("data-kxed-size").count(), 1, "{small}");
    assert!(
        small.contains("<div class=\"kxed-card-header\">"),
        "{small}"
    );
    assert!(small.contains("<div class=\"kxed-card-body\">"), "{small}");
    let large = card(crate::sdui::Size::Lg);
    assert!(large.contains("data-kxed-size=\"lg\""), "{large}");
    let sm = card(crate::sdui::Size::Sm);
    assert!(sm.contains("data-kxed-size=\"sm\""), "{sm}");
}

#[test]
fn card_without_title_or_extra_skips_header() {
    let html = Card::make()
        .child(SchemaNode::raw_html("body"))
        .render_to_string();
    assert!(!html.contains("kxed-card-header"), "{html}");
    assert!(html.contains("body"), "{html}");
}

#[test]
fn card_skips_empty_header_and_footer_and_supports_layout_builders() {
    let empty_chrome = Card::make()
        .title("")
        .extra(PreEscaped(String::new()))
        .footer(Schema::new().component(TextInput::make("hidden_footer").visible(false)))
        .child(TextInput::make("body"))
        .render_to_string();
    assert!(!empty_chrome.contains("kxed-card-header"), "{empty_chrome}");
    assert!(!empty_chrome.contains("kxed-card-footer"), "{empty_chrome}");

    assert_eq!(Card::make().hidden().render_to_string(), "");

    let card = Card::make()
        .column_span_full()
        .columns(2u8)
        .visible_when(crate::sdui::Condition::field("show_card").checked())
        .child(TextInput::make("required_in_card").required());
    let html = card.render_to_string();
    assert!(html.contains("--kxed-span-full:1 / -1"), "{html}");
    assert!(html.contains("kxed-card-body kxed-grid"), "{html}");
    assert!(html.contains("--kxed-cols:2"), "{html}");
    assert!(html.contains("x-show=\""), "{html}");
    assert!(html.contains("display:none"), "{html}");
    let schema = Schema::new().component(card);
    assert!(
        crate::sdui::Validator::from_schema(schema)
            .run(&serde_json::json!({"show_card": false, "required_in_card": ""}))
            .is_empty()
    );
}
