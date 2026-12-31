//! Section 标题后的控件与正文显隐条件：渲染位置、首屏状态，以及控件和被收起的字段在校验与提交面里的去留。

use super::render_ctx;
use crate::sdui::layouts::Section;
use crate::sdui::schema::{Dehydrator, SchemaComponentExt, Validator};
use crate::sdui::{Badge, ClosureCtx, Condition, Schema, TextInput, Toggle, Viewer};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn enabled() -> Condition {
    Condition::field("sms_enabled").checked()
}

/// 登录方式分节：启用开关在标题后，显示名随开关显隐并在收起时保留取值。
fn provider() -> Section {
    Section::make("SMS code")
        .description("Sign in with a one-time code")
        .header_actions(
            Toggle::make("sms_enabled")
                .label("Enable SMS code")
                .hidden_label(),
        )
        .body_visible_when(enabled())
        .schema(Schema::new().component(TextInput::make("sms_name").required().saved(true)))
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
        &Section::make("SMS code").header_actions(Toggle::make("sms_enabled")),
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
fn the_heading_badge_sits_beside_the_heading_and_is_skipped_when_blank() {
    let section = || {
        Section::make("SMS code").heading_badge(Badge::make(|ctx: &ClosureCtx<'_>| {
            ctx.get("status")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        }))
    };
    for section in [section(), section().collapsible()] {
        let section = section.header_actions(Toggle::make("sms_enabled"));
        let html = render(&section, &json!({"status": "Passed"}));
        let heading = html.find("<h2>SMS code</h2>").expect(&html);
        let badge = html.find("Passed").expect(&html);
        let toggle = html.find("name=\"sms_enabled\"").expect(&html);
        assert!(html.contains("class=\"kxed-section-heading\""), "{html}");
        assert!(heading < badge && badge < toggle, "{html}");

        let blank = render(&section, &json!({"status": ""}));
        assert!(
            !blank.contains("kxed-badge") && !blank.contains("kxed-section-heading"),
            "{blank}"
        );
    }
}

#[test]
fn the_heading_note_follows_the_badge_and_is_skipped_when_blank() {
    let section = Section::make("SMS code")
        .description("Sign in with a one-time code")
        .heading_badge(Badge::make("Passed"))
        .heading_note(|ctx: &ClosureCtx<'_>| {
            ctx.get("checked")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        });
    let html = render(&section, &json!({"checked": "13:05"}));
    let badge = html.find("Passed").expect(&html);
    let note = html.find("class=\"kxed-section-note\"").expect(&html);
    let mark = html.find("class=\"kxed-field-tooltip\"").expect(&html);
    assert!(badge < note && note < mark, "{html}");

    let blank = render(&section, &json!({}));
    assert!(!blank.contains("kxed-section-note"), "{blank}");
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
fn a_collapsible_section_keeps_its_help_mark_outside_details() {
    let section = Section::make("Events")
        .description("Leave blank for the platform defaults")
        .collapsed();
    let html = render(&section, &json!({}));
    assert!(html.starts_with("<section "), "{html}");
    let summary_end = html.find("</summary>").expect(&html);
    let details_end = html.find("</details>").expect(&html);
    let mark = html.find("class=\"kxed-field-tooltip\"").expect(&html);
    assert!(summary_end < details_end && details_end < mark, "{html}");
    assert!(!html.contains("kxed-section-description"), "{html}");

    let inline = render(&section.description_inline(), &json!({}));
    assert!(inline.starts_with("<details "), "{inline}");
    assert!(!inline.contains("kxed-field-tooltip"), "{inline}");
}

#[test]
fn a_collapsible_section_moves_the_suffix_into_the_body() {
    let section = || {
        provider()
            .header(("头部补充", TextInput::make("header_note").required()))
            .collapsible()
    };
    let html = render(&section(), &json!({"sms_enabled": true}));
    let summary_end = html.find("</summary>").expect(&html);
    let toggle = html.find("name=\"sms_enabled\"").expect(&html);
    let header_extra = html.find("头部补充").expect(&html);
    let name = html.find("name=\"sms_name\"").expect(&html);
    assert!(
        summary_end < toggle && toggle < header_extra && header_extra < name,
        "{html}"
    );
    // 默认两列的正文里，后缀独占一行而不是和第一个字段同排。
    assert!(
        html.contains("<div style=\"--kxed-span-full:1/-1\"><div class=\"kxed-field "),
        "{html}"
    );
    assert!(!html.contains("kxed-section-suffix"), "{html}");

    // 折叠分节的 header 槽位内字段同样参与派生收集与校验。
    let schema = Schema::new().component(section());
    assert!(schema.field_names().contains(&"header_note".to_owned()));
    assert!(
        Validator::from_schema(schema)
            .run(&json!({"sms_enabled": true, "sms_name": "SMS", "header_note": ""}))
            .contains_key("header_note")
    );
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
        || Section::make("SMS code").header_actions(Toggle::make("sms_enabled").disabled());
    let html = render(&section(), &json!({"sms_enabled": true}));
    assert!(html.contains(" disabled"), "{html}");
    assert_eq!(
        Dehydrator::from_schema(Schema::new().component(section()))
            .apply(&json!({"sms_enabled": true})),
        json!({})
    );
}

#[test]
fn container_visible_when_propagates_to_child_validation_and_dehydration() {
    use crate::sdui::layouts::{Fieldset, Grid, Group, Stack};

    let on = || Condition::field("enabled").checked();
    let toggle = || Toggle::make("enabled");
    let child = |saved: bool| {
        let field = TextInput::make("name").required();
        if saved { field.saved(true) } else { field }
    };

    type SchemaBuilder = Box<dyn Fn(bool) -> Schema>;
    let builders: [(&str, SchemaBuilder); 6] = [
        (
            "Section::body_visible_when",
            Box::new(move |saved| {
                Schema::new().component(
                    Section::make("选项")
                        .header_actions(toggle())
                        .body_visible_when(on())
                        .schema(Schema::new().component(child(saved))),
                )
            }),
        ),
        (
            "Section::visible_when",
            Box::new(move |saved| {
                Schema::new().component(toggle()).component(
                    Section::make("选项")
                        .visible_when(on())
                        .schema(Schema::new().component(child(saved))),
                )
            }),
        ),
        (
            "Stack::visible_when",
            Box::new(move |saved| {
                Schema::new().component(toggle()).component(
                    Stack::make()
                        .visible_when(on())
                        .schema(Schema::new().component(child(saved))),
                )
            }),
        ),
        (
            "Group::visible_when",
            Box::new(move |saved| {
                Schema::new().component(toggle()).component(
                    Group::make()
                        .visible_when(on())
                        .schema(Schema::new().component(child(saved))),
                )
            }),
        ),
        (
            "Grid::visible_when",
            Box::new(move |saved| {
                Schema::new().component(toggle()).component(
                    Grid::make(2u8)
                        .visible_when(on())
                        .schema(Schema::new().component(child(saved))),
                )
            }),
        ),
        (
            "Fieldset::visible_when",
            Box::new(move |saved| {
                Schema::new().component(toggle()).component(
                    Fieldset::make("选项")
                        .visible_when(on())
                        .schema(Schema::new().component(child(saved))),
                )
            }),
        ),
    ];

    let off_blank = json!({"enabled": false, "name": ""});
    let off_old = json!({"enabled": false, "name": "old"});
    let on_blank = json!({"enabled": true, "name": ""});
    let on_old = json!({"enabled": true, "name": "old"});

    for (label, build) in &builders {
        // 默认：关闭时不校验、旧值不提交。
        let schema = build(false);
        assert_eq!(
            Validator::from_schema(schema.clone()).run(&off_blank).len(),
            0,
            "{label}"
        );
        assert_eq!(
            Dehydrator::from_schema(schema.clone()).apply(&off_old),
            json!({"enabled": false}),
            "{label}"
        );
        assert_eq!(
            Validator::from_schema(schema.clone()).run(&on_blank).len(),
            1,
            "{label}"
        );
        assert_eq!(
            Dehydrator::from_schema(schema).apply(&on_old),
            on_old,
            "{label}"
        );

        // 显式 saved(true)：关闭时不校验，但旧值保留进提交面。
        let saved_schema = build(true);
        assert_eq!(
            Validator::from_schema(saved_schema.clone())
                .run(&off_blank)
                .len(),
            0,
            "{label}"
        );
        assert_eq!(
            Dehydrator::from_schema(saved_schema).apply(&off_old),
            off_old,
            "{label}"
        );
    }

    // 多层嵌套条件合取（Section::body_visible_when(a) + Grid::visible_when(b)）。
    let nested = Schema::new().component(
        Section::make("外层")
            .header_actions((Toggle::make("a"), Toggle::make("b")))
            .body_visible_when(Condition::field("a").checked())
            .schema(
                Schema::new().component(
                    Grid::make(1u8)
                        .visible_when(Condition::field("b").checked())
                        .schema(Schema::new().component(TextInput::make("secret").required())),
                ),
            ),
    );
    assert_eq!(
        Validator::from_schema(nested.clone())
            .run(&json!({"a": true, "b": false, "secret": ""}))
            .len(),
        0
    );
    assert_eq!(
        Validator::from_schema(nested)
            .run(&json!({"a": true, "b": true, "secret": ""}))
            .len(),
        1
    );

    // 纯视觉折叠：collapsed() 仍参与校验与提交。
    let collapsed = Schema::new().component(
        Section::make("高级")
            .collapsed()
            .schema(Schema::new().component(TextInput::make("token").required())),
    );
    assert_eq!(
        Validator::from_schema(collapsed.clone())
            .run(&json!({"token": ""}))
            .len(),
        1
    );
    assert_eq!(
        Dehydrator::from_schema(collapsed).apply(&json!({"token": "abc"})),
        json!({"token": "abc"})
    );
}
