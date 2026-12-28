//! entry 的通用能力：default、tooltip、链接、对齐、跨列、badge、字号字重语义色、图标与八个槽。

use super::render;
use crate::sdui::infolist::{EntryWeight, IconPosition, TextEntry};
use crate::sdui::{ClosureCtx, Color, ElementKind, Infolist, PreEscaped, Size};
use serde_json::json;

#[test]
fn a_default_keeps_formatting_while_a_placeholder_only_fills_the_gap() {
    let html = render(json!({"nickname": null, "credits": 0}), |infolist| {
        infolist
            .entry(
                TextEntry::make("nickname")
                    .default(json!("anonymous"))
                    .prefix("@"),
            )
            .entry(TextEntry::make("missing").default(json!(42)).suffix(" pts"))
            .entry(TextEntry::make("credits").default(json!(99)))
            .entry(TextEntry::make("absent").placeholder("--"))
    });

    assert!(html.contains(">@anonymous</dd>"));
    assert!(html.contains(">42 pts</dd>"));
    assert!(html.contains(">0</dd>"));
    assert!(html.contains("<span class=\"kxed-infolist-placeholder\">--</span>"));
}

#[test]
fn tooltips_ride_with_the_value_and_urls_pass_the_scheme_allowlist() {
    let html = render(json!({"email": "a@b.c", "docs": "x"}), |infolist| {
        infolist
            .entry(TextEntry::make("email").tooltip("Primary address"))
            .entry(TextEntry::make("docs").url("/docs"))
            .entry(
                TextEntry::make("docs")
                    .label("New tab")
                    .url("https://kxed.test/x")
                    .open_in_new_tab(),
            )
            .entry(
                TextEntry::make("docs")
                    .label("Blocked")
                    .url("javascript:alert(1)"),
            )
    });

    let tooltip = ElementKind::INFOLIST_ENTRY_TOOLTIP.default_classes();
    let label = html
        .split("<dt ")
        .find(|dt| dt.contains("Email"))
        .expect("email label");
    assert!(label.contains("kxed-infolist-entry-label-row"), "{label}");
    assert!(label.contains(tooltip), "{label}");
    assert!(label.contains("kxed-field-tooltip"), "{label}");
    assert!(label.contains(">Primary address<"), "{label}");
    assert!(label.contains("role=\"tooltip\""), "{label}");
    assert!(
        html.contains("<a class=\"kxed-link\" data-livecell-navigate=\"\" href=\"/docs\">x</a>")
    );
    assert!(html.contains(concat!(
        "<a class=\"kxed-link\" href=\"https://kxed.test/x\" ",
        "rel=\"noopener noreferrer\" target=\"_blank\">x</a>"
    )));
    assert!(!html.contains("javascript:"));
    assert_eq!(html.matches("kxed-link").count(), 2);
}

#[test]
fn alignment_and_column_spans_reach_the_wrapper_style() {
    let html = super::strip_kx_anchors(
        &Infolist::make(json!({"total": 12}))
            .entry(
                TextEntry::make("total")
                    .align_end()
                    .column_span(2u16)
                    .column_span_md(4u16),
            )
            .render_to_string(),
    );

    assert!(html.contains(concat!(
        "<div class=\"kxed-infolist-entry\" ",
        "style=\"text-align:end;--kxed-span:2;--kxed-span-md:4\">"
    )));
    assert!(!html.contains("grid-column"));
}

#[test]
fn badge_size_weight_and_colour_decorate_the_value_element() {
    let html = render(json!({"plan": "pro"}), |infolist| {
        infolist.entry(
            TextEntry::make("plan")
                .badge()
                .text_size(Size::Md)
                .weight(EntryWeight::Bold)
                .color(Color::Success),
        )
    });

    assert!(html.contains(&format!(
        concat!(
            "<dd class=\"kxed-infolist-entry-value {}\" ",
            "style=\"font-size:var(--kxed-font-size-md);font-weight:700;color:{}\">",
            "<span class=\"kxed-badge {}\" data-variant=\"light\">pro</span></dd>"
        ),
        Color::Success.class(),
        Color::Success.text_var(),
        Color::Success.class(),
    )));
}

/// 空值不套药丸，只出占位；占位设成空串时 `<dd>` 留空，也不出空药丸。
#[test]
fn empty_badged_values_show_the_placeholder_without_a_pill() {
    for value in [
        json!(null),
        json!(""),
        json!("0"),
        json!(0),
        json!(false),
        json!("Pro"),
    ] {
        let populated = !value.is_null() && value.as_str().is_none_or(|s| !s.trim().is_empty());
        for label in [None, Some("暂无"), Some("")] {
            let html = render(json!({"plan":value}), |list| {
                let entry = TextEntry::make("plan").badge();
                list.entry(if let Some(text) = label {
                    entry.placeholder(text)
                } else {
                    entry
                })
            });
            let placeholder = label.unwrap_or("—");
            assert_eq!(html.contains("kxed-badge"), populated, "{value}: {html}");
            assert_eq!(
                html.contains("kxed-infolist-placeholder"),
                !populated && !placeholder.is_empty(),
                "{html}"
            );
            if !populated && !placeholder.is_empty() {
                assert!(html.contains(&format!(">{placeholder}</span>")), "{html}");
            }
        }
    }
}

#[test]
fn icons_sit_beside_the_value_and_stay_hidden_from_assistive_technology() {
    let html = render(json!({"status": "ok"}), |infolist| {
        infolist
            .entry(TextEntry::make("status").icon(PreEscaped("*".to_string())))
            .entry(
                TextEntry::make("status")
                    .label("After")
                    .icon(PreEscaped("*".to_string()))
                    .icon_position(IconPosition::After),
            )
    });

    let icon = ElementKind::INFOLIST_ENTRY_ICON.default_classes();
    assert!(html.contains(&format!(
        "<span class=\"{icon}\" aria-hidden=\"true\">*</span>ok</dd>"
    )));
    assert!(html.contains(&format!(
        ">ok<span class=\"{icon}\" aria-hidden=\"true\">*</span></dd>"
    )));
}

#[test]
fn a_hidden_label_is_only_hidden_visually() {
    let html = render(json!({"id": 7}), |infolist| {
        infolist.entry(TextEntry::make("id").hidden_label())
    });

    assert!(html.contains("<dt class=\"kxed-infolist-entry-label kxed-sr-only\">Id</dt>"));
}

#[test]
fn the_eight_content_slots_render_inside_the_label_and_the_value() {
    let html = render(json!({"id": 7}), |infolist| {
        infolist.entry(
            TextEntry::make("id")
                .above_label("AL")
                .before_label("BL")
                .after_label("FL")
                .below_label("UL")
                .above_content("AC")
                .before_content("BC")
                .after_content("FC")
                .below_content("UC"),
        )
    });

    assert!(
        html.contains(&format!(
            concat!(
                "<dt class=\"kxed-infolist-entry-label\">",
                "<div class=\"{}\">AL</div>",
                "<div class=\"kxed-infolist-entry-label-row\">",
                "<div class=\"{}\">BL</div>Id<div class=\"{}\">FL</div>",
                "</div>",
                "<div class=\"{}\">UL</div></dt>"
            ),
            ElementKind::SLOT_ABOVE_LABEL.default_classes(),
            ElementKind::SLOT_BEFORE_LABEL.default_classes(),
            ElementKind::SLOT_AFTER_LABEL.default_classes(),
            ElementKind::SLOT_BELOW_LABEL.default_classes(),
        )),
        "{html}"
    );
    assert!(
        html.contains(&format!(
            concat!(
                "<dd class=\"kxed-infolist-entry-value\">",
                "<div class=\"{}\">AC</div>",
                "<div class=\"kxed-infolist-entry-value-row\">",
                "<div class=\"{}\">BC</div>7<div class=\"{}\">FC</div>",
                "</div>",
                "<div class=\"{}\">UC</div></dd>"
            ),
            ElementKind::SLOT_ABOVE_CONTENT.default_classes(),
            ElementKind::SLOT_BEFORE_CONTENT.default_classes(),
            ElementKind::SLOT_AFTER_CONTENT.default_classes(),
            ElementKind::SLOT_BELOW_CONTENT.default_classes(),
        )),
        "{html}"
    );
}

#[test]
fn hidden_label_preserves_label_slots_and_hint_renders_in_label_row() {
    let html = render(json!({"id": 7}), |infolist| {
        infolist.entry(
            TextEntry::make("id")
                .hidden_label()
                .above_label("AL")
                .before_label("BL")
                .after_label("FL")
                .below_label("UL")
                .hint("Optional"),
        )
    });

    assert!(
        html.contains("<dt class=\"kxed-infolist-entry-label\">"),
        "{html}"
    );
    assert!(
        !html.contains("<dt class=\"kxed-infolist-entry-label kxed-sr-only\">"),
        "{html}"
    );
    assert!(
        html.contains("<span class=\"kxed-sr-only\">Id</span>"),
        "{html}"
    );
    assert!(
        html.contains("<span class=\"kxed-hint kxed-infolist-entry-hint\">Optional</span>"),
        "{html}"
    );
    assert!(html.contains(">AL</div>"), "{html}");
    assert!(html.contains(">BL</div>"), "{html}");
    assert!(html.contains(">FL</div>"), "{html}");
    assert!(html.contains(">UL</div>"), "{html}");
}

#[test]
fn copyable_value_row_keeps_block_slots_and_helper_outside_the_row() {
    let html = render(json!({"token": "abc"}), |infolist| {
        infolist.entry(
            TextEntry::make("token")
                .above_content("AC")
                .before_content("BC")
                .after_content("FC")
                .below_content("UC")
                .copyable()
                .helper_text("Keep secret"),
        )
    });

    let ac = html.find(">AC</div>").expect("above_content");
    let row_start = html
        .find("<div class=\"kxed-infolist-entry-value-row\">")
        .expect("value row");
    let bc = html.find(">BC</div>").expect("before_content");
    let copy = html.find("data-kxed-copy-button").expect("copy button");
    let fc = html.find(">FC</div>").expect("after_content");
    let uc = html.find(">UC</div>").expect("below_content");
    let helper = html
        .find("<p class=\"kxed-infolist-entry-helper\">Keep secret</p>")
        .expect("helper");
    assert!(
        ac < row_start && row_start < bc && bc < copy && copy < fc && fc < uc && uc < helper,
        "{html}"
    );
}

/// 跨列只写自定义属性，`grid-column` 留给断点规则，否则 inline 声明会盖掉整条断点链。
#[test]
fn column_spans_accept_closures() {
    let html = render(json!({"total": 12}), |infolist| {
        infolist.entry(TextEntry::make("total").column_span_lg(|_: &ClosureCtx| 6u16))
    });

    assert!(html.contains("style=\"--kxed-span-lg:6\""));
    assert!(!html.contains("grid-column"));
}

#[test]
fn entry_column_span_full_emits_parent_full_width_custom_property() {
    let html = render(json!({"note": "长说明"}), |infolist| {
        infolist.entry(TextEntry::make("note").column_span_full())
    });

    assert!(html.contains("style=\"--kxed-span-full:1 / -1\""), "{html}");
    assert!(!html.contains("--kxed-span:"), "{html}");
}
