//! Section 标题后的控件与正文显隐条件：渲染位置、首屏状态，以及控件和被收起的字段在校验与提交面里的去留。

use super::render_ctx;
use crate::sdui::layouts::Section;
use crate::sdui::schema::{Dehydrator, SchemaComponentExt, Validator};
use crate::sdui::{Condition, Schema, TextInput, Toggle, Viewer};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn enabled() -> Condition {
    Condition::field("sms_enabled").checked()
}

/// 登录方式分节：启用开关在标题后，显示名随开关显隐并在收起时保留取值。
fn provider() -> Section {
    Section::make("SMS code")
        .description("Sign in with a one-time code")
        .heading_suffix(
            Toggle::make("sms_enabled")
                .label("Enable SMS code")
                .hidden_label(),
        )
        .body_visible_when(enabled())
        .schema(
            Schema::new().component(
                TextInput::make("sms_name")
                    .required()
                    .visible_when(enabled())
                    .saved(true),
            ),
        )
}

fn render(section: &Section, state: &Value) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    crate::sdui::strip_kx_anchors(
        &section.render_schema_to_string(&render_ctx(&errors, state, &viewer)),
    )
}

#[test]
fn the_heading_suffix_follows_the_heading_and_help_mark_inside_the_title_row() {
    let html = render(&provider(), &json!({"sms_enabled": true}));
    let title = html.find("class=\"kxed-section-title\"").expect(&html);
    let heading = html.find("<h2>SMS code</h2>").expect(&html);
    let mark = html.find("class=\"kxed-field-tooltip\"").expect(&html);
    let suffix = html.find("class=\"kxed-section-suffix\"").expect(&html);
    let toggle = html.find("name=\"sms_enabled\"").expect(&html);
    let body = html.find("class=\"kxed-section-body\"").expect(&html);
    assert!(
        title < heading && heading < mark && mark < suffix && suffix < toggle && toggle < body,
        "{html}"
    );
    // 开关不显示文字，仍有读屏能读到的名称。
    assert!(html.contains("Enable SMS code"), "{html}");

    let bare = render(
        &Section::make("SMS code").heading_suffix(Toggle::make("sms_enabled")),
        &json!({}),
    );
    assert!(
        bare.contains(
            "<div class=\"kxed-section-title\"><h2>SMS code</h2><div class=\"kxed-section-suffix\">"
        ),
        "{bare}"
    );
}

#[test]
fn the_body_follows_the_condition_and_starts_hidden_when_it_fails() {
    let open = render(&provider(), &json!({"sms_enabled": true}));
    let body = &open[open.find("class=\"kxed-section-body\"").expect(&open)..];
    let tag = &body[..body.find('>').expect(&open)];
    assert!(tag.contains("x-show=\""), "{open}");
    assert!(tag.contains("sms_enabled"), "{open}");
    assert!(!tag.contains("display:none"), "{open}");

    let closed = render(&provider(), &json!({"sms_enabled": false}));
    let body = &closed[closed.find("class=\"kxed-section-body\"").expect(&closed)..];
    let tag = &body[..body.find('>').expect(&closed)];
    assert!(tag.contains("style=\"display:none\""), "{closed}");
    // 收起的字段仍在页面里，打开开关不用等服务端。
    assert!(closed.contains("name=\"sms_name\""), "{closed}");

    let columns = render(
        &Section::make("SMS code")
            .columns(2u8)
            .body_visible_when(enabled()),
        &json!({}),
    );
    assert!(columns.contains("--kxed-cols:2;display:none"), "{columns}");
}

#[test]
fn a_section_without_either_option_renders_as_before() {
    let html = render(
        &Section::make("Profile").schema(Schema::new().component(TextInput::make("name"))),
        &json!({}),
    );
    assert!(
        html.starts_with("<section class=\"kxed-section\" data-kxed-surface=\"auto\"><div class=\"kxed-section-header\"><h2>Profile</h2></div><div class=\"kxed-section-body\">"),
        "{html}"
    );
    assert!(
        !html.contains("x-show") && !html.contains("kxed-section-suffix"),
        "{html}"
    );
}

#[test]
fn a_collapsible_section_moves_the_suffix_into_the_body() {
    let html = render(&provider().collapsible(), &json!({"sms_enabled": true}));
    let summary_end = html.find("</summary>").expect(&html);
    let toggle = html.find("name=\"sms_enabled\"").expect(&html);
    let name = html.find("name=\"sms_name\"").expect(&html);
    assert!(summary_end < toggle && toggle < name, "{html}");
    assert!(!html.contains("kxed-section-suffix"), "{html}");
}

#[test]
fn the_suffix_control_and_concealed_fields_follow_the_field_rules_on_submit() {
    let schema = || Schema::new().component(provider());
    // 开：开关与显示名都进提交面，必填的显示名留空会拦住提交。
    let on = json!({"sms_enabled": true, "sms_name": "SMS"});
    assert!(Validator::from_schema(schema()).run(&on).is_empty());
    assert_eq!(Dehydrator::from_schema(schema()).apply(&on), on);
    let blank = json!({"sms_enabled": true, "sms_name": ""});
    assert_eq!(Validator::from_schema(schema()).run(&blank).len(), 1);

    // 关：收起的必填字段不校验；写了 saved(true) 的字段带着 store 里的取值提交。
    let off = json!({"sms_enabled": false, "sms_name": "SMS"});
    assert!(Validator::from_schema(schema()).run(&off).is_empty());
    assert_eq!(Dehydrator::from_schema(schema()).apply(&off), off);
    let off_blank = json!({"sms_enabled": false, "sms_name": ""});
    assert!(Validator::from_schema(schema()).run(&off_blank).is_empty());

    // 整个分节不可见时，标题后的控件和正文字段一样被收集，再按可见性排除。
    let hidden = Schema::new().component(provider().visible(false));
    assert_eq!(Dehydrator::from_schema(hidden).apply(&on), json!({}));
}

#[test]
fn a_disabled_suffix_control_renders_locked_and_leaves_the_submit_surface() {
    let section =
        || Section::make("SMS code").heading_suffix(Toggle::make("sms_enabled").disabled());
    let html = render(&section(), &json!({"sms_enabled": true}));
    assert!(html.contains(" disabled"), "{html}");
    assert_eq!(
        Dehydrator::from_schema(Schema::new().component(section()))
            .apply(&json!({"sms_enabled": true})),
        json!({})
    );
}
