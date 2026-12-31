//! 统计块扩展形态与行内小组件：数字格式、趋势色、加载态、倒计时截止时间下发、Kbd、Highlight、Spoiler。

use crate::sdui::widgets::{
    Highlight, Kbd, Spoiler, Stat, StatTrend, StatWidget, css_length, format_remaining, highlight,
    iso_utc,
};
use crate::sdui::{ClosureCtx, Color, SchemaNode, render_to_string};
use std::time::{Duration, UNIX_EPOCH};

fn markup(stat: Stat) -> String {
    super::strip_kx_anchors(&StatWidget::make().stat(stat).render_to_string())
}

#[test]
fn numbers_use_precision_grouping_and_custom_separators() {
    let html = markup(
        Stat::number("Revenue", 1_234_567.891)
            .precision(2)
            .prefix("$")
            .suffix("USD"),
    );
    assert!(html.contains(">1,234,567.89</span>"), "{html}");
    assert!(html.contains("<span class=\"kxed-stat-prefix\">$</span>"));
    assert!(html.contains("<span class=\"kxed-stat-suffix\">USD</span>"));
    assert!(html.contains("class=\"kxed-stat-value-row\""));

    let european = markup(
        Stat::number("Total", -9876.5)
            .precision(1)
            .group_separator(".")
            .decimal_separator(","),
    );
    assert!(european.contains(">-9.876,5</span>"));

    let plain = markup(Stat::number("Count", 999.0).group_separator(""));
    assert!(plain.contains("<span class=\"kxed-stat-value\">999</span>"));
    assert!(!plain.contains("kxed-stat-value-row"));

    let broken = markup(Stat::number("Ratio", f64::NAN));
    assert!(broken.contains("<span class=\"kxed-stat-value kxed-stat-empty\">-</span>"));
    assert!(!broken.contains("NaN"));
}

/// 多段金额每段一个列表项，读屏与复制靠项间空格分开；缩字号按最长一段与整行的字符数。
#[test]
fn amount_stats_render_one_list_item_per_part() {
    let html = markup(Stat::amounts(
        "Deposits",
        vec!["INR 423.45".to_string(), "USDT 12.500000".to_string()],
    ));
    assert!(
        html.contains("class=\"kxed-stat-value kxed-stat-amounts\""),
        "{html}"
    );
    assert!(
        html.contains("style=\"--kxed-stat-chars:14;--kxed-stat-line-chars:26\""),
        "{html}"
    );
    assert!(
        html.contains("<span role=\"listitem\">INR 423.45</span> <span role=\"listitem\">USDT 12.500000</span>"),
        "{html}"
    );
}

/// 金额与 `NumberColumn::currency`、`NumberEntry::currency` 同一个字符串：符号进数值文本，负号在符号前。
#[test]
fn currency_stats_print_the_same_text_as_currency_columns_and_entries() {
    let revenue = markup(Stat::number("Revenue", 1_234_567.0).currency("¥"));
    assert!(revenue.contains(">¥1,234,567.00</span>"), "{revenue}");
    assert!(!revenue.contains("kxed-stat-prefix"));

    let refund = markup(Stat::number("Refund", -12.5).currency("USD "));
    assert!(refund.contains(">-USD 12.50</span>"), "{refund}");
    let yuan = markup(Stat::number("Refund", -345.0).currency("¥"));
    assert!(yuan.contains(">-¥345.00</span>"), "{yuan}");

    let entry = super::strip_kx_anchors(
        &crate::sdui::Infolist::make(serde_json::json!({"amount": -12.5}))
            .entry(crate::sdui::NumberEntry::make("amount").currency("USD "))
            .render_to_string(),
    );
    assert!(entry.contains(">-USD 12.50<"), "{entry}");
    let formatter = super::strip_kx_anchors(
        &crate::sdui::NumberFormatter::make(-12.5)
            .currency("USD ")
            .render_to_string(),
    );
    assert!(formatter.contains(">-USD 12.50<"), "{formatter}");
}

#[test]
fn trends_mark_the_value_or_add_a_tag_and_only_explicit_colors_become_the_accent() {
    let up = markup(Stat::make("Signups", "12").trend(StatTrend::Up));
    assert!(
        up.contains("style=\"color:var(--kxed-success-text)\""),
        "{up}"
    );
    assert!(up.contains("class=\"kxed-stat-value-row\"><span class=\"kxed-stat-trend kxed-stat-trend-up kxed-color-success\"><svg"), "{up}");
    assert!(up.contains("<span class=\"kxed-sr-only\">Up</span>"));
    assert!(!up.contains("kxed-stat-compare"), "{up}");

    let latency = markup(
        Stat::make("Latency", "80ms")
            .trend(StatTrend::Up)
            .trend_inverse()
            .trend_label("Slower"),
    );
    assert!(latency.contains("class=\"kxed-stat-compare kxed-color-danger\""));
    assert!(latency.contains(">Slower</span>"));

    let pinned = markup(
        Stat::make("Churn", "2%")
            .trend(StatTrend::Down)
            .color(Color::Info),
    );
    assert!(pinned.contains(
        "style=\"color:var(--kxed-info-text);--kxed-stat-accent:var(--kxed-info-text)\""
    ));
    assert!(pinned.contains("kxed-stat-trend-down kxed-color-danger\""));

    let compared = markup(
        Stat::make("Orders", "56")
            .trend(StatTrend::Down)
            .trend_label("vs last week -8%"),
    );
    assert!(
        compared.contains("<div class=\"kxed-stat\"><"),
        "{compared}"
    );
    assert!(compared.contains("<span class=\"kxed-stat-value\">56</span><div class=\"kxed-stat-meta\"><span class=\"kxed-stat-compare kxed-color-danger\"><span class=\"kxed-stat-trend kxed-stat-trend-down\" aria-hidden=\"true\"><svg"), "{compared}");
    assert!(
        compared.contains("<span class=\"kxed-sr-only\">Down</span>vs last week -8%</span>"),
        "{compared}"
    );

    let flat = markup(Stat::make("Churn", "2%").trend(StatTrend::Flat));
    assert!(flat.contains("style=\"color:var(--kxed-muted)\""));
    assert!(flat.contains("kxed-stat-trend-flat kxed-color-gray\""));
    assert!(flat.contains("<span class=\"kxed-sr-only\">No change</span>"));
}

#[test]
fn a_badge_sits_before_the_description_and_an_empty_label_hides_it() {
    let flagged = markup(
        Stat::make("Failed", "12")
            .badge("需处理", Color::Danger)
            .description("含结果不明"),
    );
    let badge = flagged
        .find("<span class=\"kxed-stat-badge kxed-color-danger\">需处理</span>")
        .expect("badge");
    assert!(badge < flagged.find("kxed-stat-description").expect("note"));

    let quiet = markup(Stat::make("Failed", "0").badge(|_: &ClosureCtx<'_>| "", Color::Danger));
    assert!(!quiet.contains("kxed-stat-badge"), "{quiet}");
    assert!(!quiet.contains("kxed-stat-meta"), "{quiet}");
}

#[test]
fn missing_data_shows_a_dash_drops_the_chip_and_keeps_the_chart_slot() {
    for stat in [
        Stat::number("Sales", f64::NAN),
        Stat::make("Sales", ""),
        Stat::amounts("Sales", Vec::<String>::new()),
    ] {
        let html = markup(
            stat.prefix("$")
                .trend(StatTrend::Up)
                .trend_label("5%")
                .chart([1.0, 2.0]),
        );
        assert!(html.contains("kxed-stat-empty\">-</span>"), "{html}");
        assert!(html.contains("kxed-stat-chart-empty"), "{html}");
        for absent in ["kxed-stat-compare", "kxed-stat-prefix", "<polyline"] {
            assert!(!html.contains(absent), "{absent}: {html}");
        }
    }
}

#[test]
fn long_readings_fit_the_card_and_amounts_take_a_full_phone_row() {
    let short = markup(Stat::make("Users", "12,480"));
    assert!(short.contains("<div class=\"kxed-stat\">"), "{short}");
    assert!(!short.contains("--kxed-stat-chars"), "{short}");

    let long = markup(Stat::make("Sales", "₹128,496,012"));
    assert!(
        long.contains("class=\"kxed-stat kxed-stat-wide\""),
        "{long}"
    );
    assert!(long.contains("style=\"--kxed-stat-chars:12\""), "{long}");

    let url = markup(Stat::make("Link", "https://example.test/a/very/long/path"));
    assert!(!url.contains("--kxed-stat-chars"), "{url}");
}

#[test]
fn loading_stats_replace_the_value_with_a_busy_skeleton() {
    let html = markup(
        Stat::make("Revenue", "$ 10")
            .loading(true)
            .loading_label("Loading revenue")
            .chart([1.0, 2.0]),
    );
    assert!(html.contains("aria-busy=\"true\""));
    assert!(html.contains("kxed-stat-skeleton"));
    assert!(html.contains("Loading revenue"));
    assert!(!html.contains("$ 10"));
    assert!(!html.contains("<svg"));
}

#[test]
fn countdowns_ship_only_the_deadline_and_let_the_browser_tick() {
    let deadline_ms = 1_790_000_000_000_u64;
    let deadline = UNIX_EPOCH + Duration::from_millis(deadline_ms);
    let html = markup(
        Stat::countdown("Sale ends", deadline)
            .countdown_format("D HH:mm:ss")
            .countdown_finish("saleEnded"),
    );

    assert!(html.contains("role=\"timer\""));
    assert!(html.contains(&format!("data-kxed-deadline=\"{deadline_ms}\"")));
    assert!(html.contains("datetime=\"2026-09-21T14:13:20Z\""), "{html}");
    assert!(html.contains("data-kxed-format=\"D HH:mm:ss\""));
    assert!(html.contains("data-kxed-finish=\"saleEnded\""));
    assert!(html.contains("x-text=\"text\""));
    assert!(html.contains("x-data=\"kxedCountdown()\""));
    crate::sdui::csp_subset::assert_csp_subset(&html);

    let expired = markup(Stat::countdown("Done", UNIX_EPOCH));
    assert!(expired.contains(">00:00:00</time>"));
    assert!(!expired.contains("data-kxed-finish"));
}

#[test]
fn remaining_time_and_deadlines_format_without_a_clock_dependency() {
    assert_eq!(format_remaining(90_061_000, "D HH:mm:ss"), "1 01:01:01");
    assert_eq!(format_remaining(90_061_000, "HH:mm:ss"), "25:01:01");
    assert_eq!(format_remaining(-5, "mm:ss"), "00:00");
    assert_eq!(iso_utc(UNIX_EPOCH), "1970-01-01T00:00:00Z");
    assert_eq!(
        iso_utc(UNIX_EPOCH + Duration::from_secs(951_782_400)),
        "2000-02-29T00:00:00Z"
    );
    assert_eq!(
        iso_utc(UNIX_EPOCH - Duration::from_secs(1)),
        "1969-12-31T23:59:59Z"
    );
}

#[test]
fn kbd_nests_keys_of_a_combination() {
    assert_eq!(
        super::strip_kx_anchors(&Kbd::make("Esc").render_to_string()),
        "<kbd class=\"kxed-kbd\">Esc</kbd>"
    );
    let combo = super::strip_kx_anchors(&Kbd::keys(["Ctrl", "<K>"]).render_to_string());
    assert_eq!(
        combo,
        "<kbd class=\"kxed-kbd-combo\"><kbd class=\"kxed-kbd\">Ctrl</kbd>+<kbd class=\"kxed-kbd\">&lt;K&gt;</kbd></kbd>"
    );
}

#[test]
fn highlight_marks_case_insensitive_matches_and_escapes_everything() {
    let html = super::strip_kx_anchors(&render_to_string(|sink| {
        highlight("Kxed <b>kxed</b> Rust", &["KXED", "rust", ""], sink)
    }));
    assert_eq!(
        html,
        "<mark class=\"kxed-highlight\">Kxed</mark> &lt;b&gt;<mark class=\"kxed-highlight\">kxed</mark>&lt;/b&gt; <mark class=\"kxed-highlight\">Rust</mark>"
    );
    assert_eq!(
        super::strip_kx_anchors(&render_to_string(|sink| highlight(
            "nothing",
            &["zzz"],
            sink
        ))),
        "nothing"
    );

    let longest = super::strip_kx_anchors(
        &Highlight::make("abcd")
            .terms(vec!["ab".to_string(), "abc".to_string()])
            .render_to_string(),
    );
    assert_eq!(longest, "<mark class=\"kxed-highlight\">abc</mark>d");
}

#[test]
fn spoiler_clips_long_content_behind_an_accessible_toggle() {
    let html = super::strip_kx_anchors(
        &Spoiler::make("bio")
            .max_height("8rem")
            .content(SchemaNode::view("long text"))
            .render_to_string(),
    );
    assert!(html.contains("style=\"--kxed-spoiler-max:8rem\""));
    assert!(html.contains("id=\"bio-spoiler\" class=\"kxed-spoiler-body kxed-spoiler-clipped\""));
    assert!(html.contains("aria-controls=\"bio-spoiler\""));
    assert!(html.contains("aria-expanded=\"false\""));
    assert!(html.contains("x-cloak"));
    assert!(html.contains(">Show more</span><span aria-hidden=\"true\"><svg"));

    let open = super::strip_kx_anchors(
        &Spoiler::make("bio")
            .expanded(true)
            .max_height("1rem;position:fixed")
            .render_to_string(),
    );
    assert!(open.contains("--kxed-spoiler-max:100px"));
    assert!(!open.contains("position:fixed"));
    assert!(open.contains("aria-expanded=\"true\""));
    assert!(open.contains(">Show less</span>"));
    assert!(!open.contains("class=\"kxed-spoiler-body kxed-spoiler-clipped\""));
}

#[test]
fn css_lengths_only_accept_plain_numbers_with_units() {
    assert_eq!(css_length(" 12.5rem "), Some("12.5rem"));
    assert_eq!(css_length("40%"), Some("40%"));
    for rejected in [
        "",
        "rem",
        "1..2px",
        "-1px",
        "1px;color:red",
        "calc(1px)",
        "1e3px",
    ] {
        assert_eq!(css_length(rejected), None, "{rejected}");
    }
}
