//! 文本 entry：取值路径、空值判定、截断与转义。

use super::render;
use crate::sdui::ClosureCtx;
use crate::sdui::infolist::TextEntry;
use serde_json::{Value, json};

const PLACEHOLDER: &str = "<span class=\"kxed-infolist-placeholder\">unset</span>";

#[test]
fn a_dotted_path_reaches_nested_records_and_a_missing_one_falls_back() {
    let html = render(
        json!({"team": {"lead": {"name": "Ada"}}, "id": 3}),
        |infolist| {
            infolist
                .entry(TextEntry::make("team.lead.name").label("Lead"))
                .entry(TextEntry::make("team.lead.email").placeholder("unset"))
                .entry(TextEntry::make("team.missing.name").placeholder("unset"))
                .entry(TextEntry::make("id.name").placeholder("unset"))
        },
    );

    assert!(html.contains(
        "<dt class=\"kxed-infolist-entry-label\">Lead</dt><dd class=\"kxed-infolist-entry-value\">Ada</dd>"
    ));
    assert_eq!(html.matches(PLACEHOLDER).count(), 3);
    assert!(html.contains("<dt class=\"kxed-infolist-entry-label\">Team lead email</dt>"));
}

#[test]
fn a_viewer_time_zone_entry_writes_a_local_time_element_with_affixes_outside() {
    let html = render(
        json!({"placed_at": "2026-11-22T08:05:09.123Z", "note": "", "label": "plain"}),
        |infolist| {
            infolist
                .entry(
                    TextEntry::make("placed_at")
                        .prefix("at ")
                        .viewer_time_zone(),
                )
                .entry(
                    TextEntry::make("note")
                        .viewer_time_zone()
                        .placeholder("unset"),
                )
                .entry(
                    TextEntry::make("label")
                        .format_state_using("custom")
                        .viewer_time_zone(),
                )
        },
    );
    assert!(html.contains("at <time "), "{html}");
    assert!(
        html.contains("data-livecell-local-time=\"datetime\""),
        "{html}"
    );
    assert!(
        html.contains("datetime=\"2026-11-22T08:05:09.123Z\""),
        "{html}"
    );
    assert!(
        html.contains("title=\"2026-11-22 08:05:09 UTC+00:00\""),
        "{html}"
    );
    assert!(html.contains(">2026-11-22 08:05:09</time>"), "{html}");
    assert!(html.contains(PLACEHOLDER), "{html}");
    assert!(html.contains(">custom</dd>"), "{html}");
    assert_eq!(html.matches("<time").count(), 1, "{html}");
}

/// 派生详情沿用表单字段的 label，敏感字段与不可见字段不进只读页。
#[test]
fn a_schema_derived_infolist_lists_visible_form_fields() {
    let form = crate::sdui::Schema::new()
        .component(crate::sdui::TextInput::make("title").label("Headline"))
        .component(crate::sdui::TextInput::make("status"))
        .component(crate::sdui::TextInput::make("secret").sensitive())
        .component(crate::sdui::TextInput::make("draft_note").visible(false));
    let record = json!({"title": "Ship", "status": "draft", "secret": "s3", "draft_note": "n"});
    let html = super::strip_kx_anchors(
        &crate::sdui::infolist::Infolist::from_schema(record, form).render_to_string(),
    );

    assert!(html.contains("<dt class=\"kxed-infolist-entry-label\">Headline</dt><dd class=\"kxed-infolist-entry-value\">Ship</dd>"));
    assert!(html.contains("<dt class=\"kxed-infolist-entry-label\">Status</dt>"));
    assert!(!html.contains("s3"), "{html}");
    assert!(!html.contains("Draft note"), "{html}");
}

#[test]
fn null_and_blank_reach_the_placeholder_while_false_and_zero_stay_visible() {
    let html = render(
        json!({"nickname": null, "bio": "", "verified": false, "credits": 0}),
        |infolist| {
            infolist
                .entry(TextEntry::make("nickname").placeholder("null"))
                .entry(TextEntry::make("bio").placeholder("blank"))
                .entry(TextEntry::make("absent").placeholder("missing"))
                .entry(TextEntry::make("verified"))
                .entry(TextEntry::make("credits"))
        },
    );

    for empty in ["null", "blank", "missing"] {
        assert!(
            html.contains(&format!(
                "<span class=\"kxed-infolist-placeholder\">{empty}</span>"
            )),
            "{empty} did not reach its placeholder"
        );
    }
    assert!(
        html.contains(
            "<span class=\"kxed-badge kxed-color-gray\" data-variant=\"light\">No</span>"
        )
    );
    assert!(html.contains("<dd class=\"kxed-infolist-entry-value\">0</dd>"));
}

#[test]
fn an_empty_value_shows_a_dash_unless_the_placeholder_is_cleared() {
    let html = render(json!({"nickname": null}), |infolist| {
        infolist.entry(TextEntry::make("nickname"))
    });
    assert!(html.contains("<span class=\"kxed-infolist-placeholder\">—</span>"));

    let cleared = render(json!({"nickname": null}), |infolist| {
        infolist.entry(TextEntry::make("nickname").placeholder(""))
    });
    assert!(cleared.contains("<dd class=\"kxed-infolist-entry-value\"></dd>"));
    assert!(!cleared.contains("kxed-infolist-placeholder"));
}

#[test]
fn the_character_limit_counts_characters_not_bytes() {
    let html = render(
        json!({"title": "汉字标题很长", "mixed": "aé漢字", "short": "漢", "spaced": "ab cd"}),
        |infolist| {
            infolist
                .entry(TextEntry::make("title").limit(3))
                .entry(TextEntry::make("mixed").limit(2))
                .entry(TextEntry::make("short").limit(5))
                .entry(TextEntry::make("spaced").limit(3))
        },
    );

    assert!(html.contains("<dd class=\"kxed-infolist-entry-value\">汉字标...</dd>"));
    assert!(html.contains("<dd class=\"kxed-infolist-entry-value\">aé...</dd>"));
    assert!(html.contains("<dd class=\"kxed-infolist-entry-value\">漢</dd>"));
    assert!(html.contains("<dd class=\"kxed-infolist-entry-value\">ab...</dd>"));
}

#[test]
fn entries_escape_record_content_and_fall_back_to_a_placeholder() {
    let html = render(
        json!({"note": "<script>alert(1)</script>", "empty": null}),
        |infolist| {
            infolist
                .entry(TextEntry::make("note"))
                .entry(TextEntry::make("empty").placeholder("--"))
                .entry(TextEntry::make("note").limit(6).badge())
                .entry(TextEntry::make("note").prefix("[").suffix("]").limit(4))
        },
    );

    assert!(!html.contains("<script>"));
    assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(html.contains("<span class=\"kxed-infolist-placeholder\">--</span>"));
    assert!(html.contains("<span class=\"kxed-badge\" data-variant=\"light\">&lt;scrip...</span>"));
    assert!(html.contains(">[&lt;scr...]</dd>"));
}

#[test]
fn formatted_text_replaces_the_default_state_and_still_escapes() {
    let html = render(json!({"amount": 1250}), |infolist| {
        infolist.entry(
            TextEntry::make("amount")
                .format_state_using(|ctx: &ClosureCtx| {
                    let amount = ctx.get("amount").and_then(Value::as_i64).unwrap_or(0);
                    format!("<{}>", amount / 100)
                })
                .label("Total"),
        )
    });

    assert!(html.contains("<dd class=\"kxed-infolist-entry-value\">&lt;12&gt;</dd>"));
}

/// HTML 是显式出口而不是默认：同一段记录内容只有调用了 `html` 才不转义，且出口先按白名单清洗。
#[test]
fn html_is_the_only_way_out_of_escaping_and_it_is_sanitized() {
    let note = "<strong onclick=\"alert(1)\">bold</strong><script>alert(2)</script>";
    let html = render(json!({ "note": note }), |infolist| {
        infolist
            .entry(TextEntry::make("note").html())
            .entry(TextEntry::make("note").label("Escaped"))
    });

    assert!(
        html.contains("<dd class=\"kxed-infolist-entry-value\"><strong>bold</strong></dd>"),
        "{html}"
    );
    assert!(!html.contains("<script"), "{html}");
    assert!(
        html.contains("<dd class=\"kxed-infolist-entry-value\">&lt;strong"),
        "{html}"
    );
}

#[test]
fn markdown_renders_through_the_markdown_body_without_raw_html() {
    let body = "## Specs\n\n- Material: TPU\n\n<script>alert(1)</script>";
    let html = render(json!({ "body": body }), |infolist| {
        infolist.entry(TextEntry::make("body").markdown())
    });
    assert!(html.contains("class=\"kxed-markdown-body\""), "{html}");
    assert!(html.contains("<h2>Specs</h2>"), "{html}");
    assert!(html.contains("<li>Material: TPU</li>"), "{html}");
    assert!(!html.contains("<script"), "{html}");
}

#[test]
fn boolean_json_values_render_semantic_light_badges_and_support_raw_bool() {
    let record = json!({
        "enabled": true,
        "archived": false,
        "literal": "true"
    });
    let html = render(record.clone(), |infolist| {
        infolist
            .entry(TextEntry::make("enabled"))
            .entry(TextEntry::make("archived"))
            .entry(TextEntry::make("enabled").raw_bool().label("Raw enabled"))
            .entry(TextEntry::make("archived").raw_bool().label("Raw archived"))
            .entry(TextEntry::make("enabled").badge().label("Badged enabled"))
            .entry(
                TextEntry::make("enabled")
                    .format_state_using("custom-yes")
                    .label("Custom"),
            )
            .entry(TextEntry::make("literal"))
    });
    assert!(
        html.contains(
            "<span class=\"kxed-badge kxed-color-success\" data-variant=\"light\">Yes</span>"
        ),
        "{html}"
    );
    assert!(
        html.contains(
            "<span class=\"kxed-badge kxed-color-gray\" data-variant=\"light\">No</span>"
        ),
        "{html}"
    );
    assert!(
        html.contains("<dd class=\"kxed-infolist-entry-value\">true</dd>"),
        "{html}"
    );
    assert!(
        html.contains("<dd class=\"kxed-infolist-entry-value\">false</dd>"),
        "{html}"
    );
    assert!(html.contains(">custom-yes</dd>"), "{html}");
    // 配合 `.badge()` 时不嵌套两层 badge。
    assert!(
        !html
            .contains("<span class=\"kxed-badge\" data-variant=\"light\"><span class=\"kxed-badge"),
        "{html}"
    );

    let zh = crate::sdui::i18n::Locale::parse("zh-CN").unwrap();
    let page = crate::sdui::RenderCtx::new("p", 0).with_locale(&zh, None);
    let zh_ctx = ClosureCtx::empty().with_page_language(page);
    let zh_html =
        super::strip_kx_anchors(&crate::sdui::SchemaComponentExt::render_schema_to_string(
            &crate::sdui::infolist::Infolist::make(record)
                .entry(TextEntry::make("enabled"))
                .entry(TextEntry::make("archived")),
            &zh_ctx,
        ));
    assert!(
        zh_html.contains(
            "<span class=\"kxed-badge kxed-color-success\" data-variant=\"light\">是</span>"
        ),
        "{zh_html}"
    );
    assert!(
        zh_html.contains(
            "<span class=\"kxed-badge kxed-color-gray\" data-variant=\"light\">否</span>"
        ),
        "{zh_html}"
    );
}

#[test]
fn label_for_and_labels_map_enum_values_for_plain_and_badged_text_entries() {
    let html = render(
        json!({"status": "paid", "channel": "pix", "other": "unknown", "empty": null}),
        |infolist| {
            infolist
                .entry(
                    TextEntry::make("status")
                        .badge()
                        .labels([("pending", "待支付"), ("paid", "已支付")])
                        .label_for("paid", "支付完成"),
                )
                .entry(TextEntry::make("channel").label_for("pix", "PIX 即时付"))
                .entry(TextEntry::make("other").label_for("known", "已知"))
                .entry(
                    TextEntry::make("empty")
                        .label_for("", "不应命中")
                        .placeholder("--"),
                )
        },
    );
    assert!(
        html.contains("<span class=\"kxed-badge\" data-variant=\"light\">支付完成</span>"),
        "{html}"
    );
    assert!(
        html.contains("<dd class=\"kxed-infolist-entry-value\">PIX 即时付</dd>"),
        "{html}"
    );
    assert!(
        html.contains("<dd class=\"kxed-infolist-entry-value\">unknown</dd>"),
        "{html}"
    );
    assert!(
        html.contains("<span class=\"kxed-infolist-placeholder\">--</span>"),
        "{html}"
    );
}
