//! 键值对、布尔、地址、代码与数值 entry：形状不符时退回占位或原文，记录内容一律转义。

use super::render;
use crate::sdui::infolist::{BooleanEntry, CodeEntry, KeyValuesEntry, NumberEntry, UrlEntry};
use crate::sdui::{Color, PreEscaped};
use serde_json::json;

#[test]
fn key_value_entries_expand_objects_and_reject_other_shapes() {
    let html = render(
        json!({
            "meta": {"region": "eu", "tier": "gold"},
            "tags": ["a"],
            "empty": {},
            "unsafe": {"<k>": "<v>"}
        }),
        |infolist| {
            infolist
                .entry(KeyValuesEntry::make("meta"))
                .entry(KeyValuesEntry::make("tags").placeholder("not an object"))
                .entry(KeyValuesEntry::make("empty").placeholder("empty"))
                .entry(KeyValuesEntry::make("unsafe"))
        },
    );

    assert!(html.contains(concat!(
        "<dl class=\"kxed-infolist-key-values\">",
        "<dt>region</dt><dd>eu</dd><dt>tier</dt><dd>gold</dd></dl>"
    )));
    assert!(html.contains("<span class=\"kxed-infolist-placeholder\">not an object</span>"));
    assert!(html.contains("<span class=\"kxed-infolist-placeholder\">empty</span>"));
    assert!(html.contains("&lt;k&gt;"));
    assert!(!html.contains("<k>"));
}

#[test]
fn boolean_entries_pick_an_icon_and_a_semantic_colour_per_state() {
    let html = render(
        json!({"active": true, "banned": false, "unknown": null}),
        |infolist| {
            infolist
                .entry(BooleanEntry::make("active"))
                .entry(BooleanEntry::make("banned"))
                .entry(BooleanEntry::make("unknown").placeholder("--"))
        },
    );

    assert!(html.contains(&format!(
        "<span class=\"kxed-badge kxed-infolist-boolean {}\" data-variant=\"light\"><span aria-hidden=\"true\"><svg",
        Color::Success.class()
    )));
    assert!(html.contains("<span>true</span></span>"), "{html}");
    assert!(html.contains(&format!(
        "<span class=\"kxed-badge kxed-infolist-boolean {}\" data-variant=\"light\"><span aria-hidden=\"true\"><svg",
        Color::Gray.class()
    )));
    assert!(html.contains("<span>false</span></span>"), "{html}");
    assert!(html.contains("<span class=\"kxed-infolist-placeholder\">--</span>"));
    assert_eq!(html.matches("<svg").count(), 2);
}

#[test]
fn boolean_entries_take_product_icons_labels_and_colours() {
    let html = render(json!({"active": "yes"}), |infolist| {
        infolist.entry(
            BooleanEntry::make("active")
                .true_icon(PreEscaped("Y".to_string()))
                .true_color(Color::Primary)
                .true_label("Enabled"),
        )
    });

    assert!(html.contains(&format!(
        "<span class=\"kxed-badge kxed-infolist-boolean {}\" data-variant=\"light\"><span aria-hidden=\"true\">Y</span><span>Enabled</span></span>",
        Color::Primary.class()
    )));
}

#[test]
fn url_entries_link_safe_addresses_and_fall_back_to_text_for_the_rest() {
    let html = render(
        json!({
            "site": "https://kxed.test/docs",
            "evil": "javascript:alert(1)",
            "none": null
        }),
        |infolist| {
            infolist
                .entry(UrlEntry::make("site").link_text("Docs").open_in_new_tab())
                .entry(UrlEntry::make("evil"))
                .entry(UrlEntry::make("none").placeholder("--"))
        },
    );

    assert!(html.contains(concat!(
        "<a class=\"kxed-infolist-url\" href=\"https://kxed.test/docs\" ",
        "rel=\"noopener noreferrer\" target=\"_blank\">Docs</a>"
    )));
    assert!(!html.contains("href=\"javascript:"));
    assert!(html.contains(">javascript:alert(1)</dd>"));
    assert!(html.contains("<span class=\"kxed-infolist-placeholder\">--</span>"));
}

#[test]
fn url_entries_truncate_only_the_link_text() {
    let html = render(json!({"site": "/docs/getting-started"}), |infolist| {
        infolist.entry(UrlEntry::make("site").limit(5))
    });

    assert!(html.contains(concat!(
        "<a class=\"kxed-infolist-url\" data-livecell-navigate=\"\" ",
        "href=\"/docs/getting-started\">/docs...</a>"
    )));
}

#[test]
fn code_entries_keep_whitespace_and_still_escape_the_record() {
    let html = render(
        json!({"snippet": "<script>\n  alert(1)", "blank": null}),
        |infolist| {
            infolist
                .entry(CodeEntry::make("snippet").syntax("html"))
                .entry(CodeEntry::make("blank").placeholder("--"))
        },
    );

    assert!(html.contains(concat!(
        "<div class=\"kxed-infolist-code-box\">",
        "<span class=\"kxed-infolist-code-language\">html</span>",
        "<pre class=\"kxed-infolist-code\" tabindex=\"0\" data-language=\"html\">",
        "<code>&lt;script&gt;\n  alert(1)</code></pre>"
    )));
    assert!(!html.contains("<script>"));
    // 复制键缺省开启，空值不出复制键。
    assert_eq!(html.matches("data-kxed-copy-button").count(), 1);
    assert!(html.contains("<span class=\"kxed-infolist-placeholder\">--</span>"));
}

/// 与 `NumberColumn::currency` 同一个字符串：符号、千分位、两位小数，负号在符号前。
#[test]
fn number_entries_format_amounts_like_the_number_column() {
    let html = render(
        json!({
            "amount": 1234567,
            "refund": "-12.5",
            "weight": 4.26,
            "note": "<n/a>",
            "missing": null
        }),
        |infolist| {
            infolist
                .entry(NumberEntry::make("amount").currency("¥"))
                .entry(NumberEntry::make("refund").currency("USD "))
                .entry(NumberEntry::make("weight").precision(1).suffix(" kg"))
                .entry(NumberEntry::make("note"))
                .entry(NumberEntry::make("missing"))
        },
    );

    assert!(html.contains(">¥1,234,567.00<"), "{html}");
    assert!(html.contains(">-USD 12.50<"), "{html}");
    assert!(html.contains(">4.3 kg<"), "{html}");
    assert!(html.contains("&lt;n/a&gt;"), "{html}");
    assert!(
        html.contains("<span class=\"kxed-infolist-placeholder\">—</span>"),
        "{html}"
    );
}

#[test]
fn number_entries_read_dynamic_currency_from_the_same_record() {
    let brl = render(
        json!({"amount": 12345.6, "currency": "BRL", "refund": -12.5, "nested": {"ccy": "INR"}}),
        |infolist| {
            infolist
                .entry(NumberEntry::make("amount").currency_field("currency"))
                .entry(NumberEntry::make("refund").currency_field("currency"))
                .entry(NumberEntry::make("amount").currency_field("nested.ccy"))
        },
    );
    assert!(brl.contains(">BRL 12,345.60<"), "{brl}");
    assert!(brl.contains(">-BRL 12.50<"), "{brl}");
    assert!(brl.contains(">INR 12,345.60<"), "{brl}");

    let fallback = render(
        json!({"amount": 9876, "usd": "USD", "sym": "¥", "empty": null}),
        |infolist| {
            infolist
                .entry(NumberEntry::make("amount").currency_field("usd"))
                .entry(NumberEntry::make("amount").currency_field("sym"))
                .entry(NumberEntry::make("amount").currency_field("empty"))
        },
    );
    assert!(fallback.contains(">USD 9,876.00<"), "{fallback}");
    assert!(fallback.contains(">¥9,876.00<"), "{fallback}");
    assert!(fallback.contains(">9,876.00<"), "{fallback}");
}
