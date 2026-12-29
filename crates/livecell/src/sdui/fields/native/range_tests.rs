//! RangePicker 的合同：起止文本输入与自定义区间月历浮层、隐藏载体、单端禁用、清空按钮与服务端区间规则。

use super::{DateRange, RangePicker, RangePreset};
use crate::sdui::schema::{ClosureCtx, Validator};
use crate::sdui::{RenderOperation, SchemaComponentExt, Viewer};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn render_with(field: &RangePicker, state: Value, restore: bool) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, restore);
    let html = field.render_schema_to_string(&ctx);
    crate::sdui::csp_subset::assert_csp_subset(&html);
    html
}

fn input<'a>(html: &'a str, marker: &str) -> &'a str {
    html.split("<input")
        .skip(1)
        .map(|tag| tag.split('>').next().unwrap_or(tag))
        .find(|tag| tag.contains(marker))
        .unwrap_or_else(|| panic!("no input with {marker}: {html}"))
}

fn errors(field: &RangePicker, state: Value) -> Vec<String> {
    Validator::new()
        .field(field)
        .run(&state)
        .remove("stay")
        .unwrap_or_default()
}

fn trigger(html: &str) -> &str {
    let at = html
        .find("kxed-date-input\"")
        .unwrap_or_else(|| panic!("no date trigger: {html}"));
    let start = html[..at].rfind("<button").unwrap();
    &html[start..start + html[start..].find("</button>").unwrap()]
}

#[test]
fn a_button_trigger_shows_both_dates_and_hidden_state_feeds_one_carrier() {
    let html = render_with(
        &RangePicker::make("stay").label("Stay"),
        json!({"stay": "2026-01-05/2026-01-10"}),
        true,
    );
    assert!(html.contains("data-livecell-date-range"), "{html}");
    assert!(!html.contains("type=\"date\""), "{html}");
    assert!(html.contains("kxed-range-calendar"), "{html}");
    assert!(html.contains("data-kxed-range-edge=\"start\""), "{html}");
    assert!(html.contains("data-kxed-range-edge=\"end\""), "{html}");
    assert!(html.contains("data-kxed-in-range=\"true\""), "{html}");
    let button = trigger(&html);
    assert!(button.contains("id=\"stay\""), "{button}");
    assert!(button.contains("type=\"button\""), "{button}");
    assert!(button.contains("aria-haspopup=\"dialog\""), "{button}");
    assert!(button.contains("x-on:click=\"toggle()\""), "{button}");
    assert!(
        button.contains("data-kxed-range-text=\"start\" data-kxed-placeholder=\"Start date\""),
        "{button}"
    );
    assert!(button.contains("-->2026-01-05<!--"), "{button}");
    assert!(button.contains("-->2026-01-10<!--"), "{button}");
    let start = input(&html, "data-kxed-range-part=\"start\"");
    let end = input(&html, "data-kxed-range-part=\"end\"");
    let carrier = input(&html, "data-kxed-carrier");
    for part in [start, end, carrier] {
        assert!(part.contains(" hidden"), "{part}");
    }
    assert!(start.contains("value=\"2026-01-05\""), "{start}");
    assert!(end.contains("value=\"2026-01-10\""), "{end}");
    assert!(
        carrier.contains("value=\"2026-01-05/2026-01-10\""),
        "{carrier}"
    );
    assert!(carrier.contains("name=\"stay\""), "{carrier}");
    assert!(
        carrier.contains("data-livecell-restore=\"field:stay\""),
        "{carrier}"
    );
    assert!(!start.contains("name="), "{start}");
    assert!(!start.contains("data-livecell-restore"), "{start}");
    assert!(!end.contains("data-livecell-restore"), "{end}");
}

#[test]
fn the_calendar_ships_an_empty_status_region_for_the_end_date_prompt() {
    let html = render_with(&RangePicker::make("stay"), json!({}), false);
    let html = crate::sdui::strip_kx_anchors(&html);
    assert!(
        html.contains("role=\"status\" data-kxed-range-status=\"Select an end date\"></p>"),
        "{html}"
    );
}

#[test]
fn a_deferred_range_submits_only_the_carrier_not_each_date() {
    let html = render_with(&RangePicker::make("stay"), json!({}), false);
    let carrier = input(&html, "data-kxed-carrier");
    assert!(
        carrier.contains("data-livecell-bind=\"field:stay\""),
        "{carrier}"
    );
    for part in ["start", "end"] {
        let control = input(&html, &format!("data-kxed-range-part=\"{part}\""));
        assert!(!control.contains("data-livecell-bind"), "{control}");
    }
}

#[test]
fn declared_bounds_disable_out_of_range_days_and_reach_the_browser_plugin() {
    let html = render_with(
        &RangePicker::make("stay")
            .min("2026-02-05")
            .max("2026-02-20"),
        json!({"stay": "2026-02-10/2026-02-12"}),
        false,
    );
    assert!(
        html.contains("data-kxed-range-min=\"2026-02-05\""),
        "{html}"
    );
    assert!(
        html.contains("data-kxed-range-max=\"2026-02-20\""),
        "{html}"
    );
    let day_tag = |iso: &str| {
        let marker = format!("data-kxed-range-date=\"{iso}\"");
        let at = html.find(&marker).unwrap_or_else(|| panic!("{marker}"));
        let start = html[..at].rfind('<').unwrap();
        let end = at + html[at..].find('>').unwrap();
        &html[start..end]
    };
    assert!(day_tag("2026-02-04").contains(" disabled"));
    assert!(!day_tag("2026-02-05").contains(" disabled"));
    assert!(!day_tag("2026-02-20").contains(" disabled"));
    assert!(day_tag("2026-02-21").contains(" disabled"));
}

#[test]
fn clearing_needs_a_value_and_an_editable_field() {
    let clear = "[&quot;stay&quot;,&quot;&quot;]";
    let state = json!({"stay": "2026-01-05/2026-01-10"});
    let html = render_with(&RangePicker::make("stay").clearable(), state.clone(), false);
    assert!(html.contains(clear), "{html}");
    assert!(html.contains("aria-label=\"Clear\""), "{html}");
    let empty = render_with(&RangePicker::make("stay").clearable(), json!({}), false);
    assert!(!empty.contains(clear), "{empty}");
    let disabled = render_with(
        &RangePicker::make("stay").clearable().disabled(),
        state.clone(),
        false,
    );
    assert!(!disabled.contains(clear), "{disabled}");
    assert!(input(&disabled, "range-part=\"start\"").contains(" disabled"));
    assert!(input(&disabled, "range-part=\"end\"").contains(" disabled"));
    let button = trigger(&disabled);
    assert!(button.contains(" disabled"), "{button}");
    assert!(!button.contains("x-on:click"), "{button}");
    let plain = render_with(&RangePicker::make("stay"), state, false);
    assert!(!plain.contains(clear), "{plain}");
}

#[test]
fn clearing_blanks_both_date_controls_before_the_server_answers() {
    let html = render_with(
        &RangePicker::make("stay").clearable(),
        json!({"stay": "2026-01-05/2026-01-10"}),
        false,
    );
    for part in ["start", "end"] {
        let control = input(&html, &format!("range-part=\"{part}\""));
        assert!(
            control.contains("data-livecell-selected-label=\"stay\""),
            "{control}"
        );
    }
    assert!(html.contains("data-livecell-label=\"\""), "{html}");
}

#[test]
fn one_end_can_be_disabled_on_its_own() {
    let html = render_with(
        &RangePicker::make("stay").disabled_start_if(true),
        json!({"stay": "2026-01-05/2026-01-10"}),
        false,
    );
    assert!(
        input(&html, "range-part=\"start\"").contains(" disabled"),
        "{html}"
    );
    assert!(
        !input(&html, "range-part=\"end\"").contains(" disabled"),
        "{html}"
    );
    assert!(
        !trigger(&html).contains(" disabled"),
        "one open end keeps the trigger usable"
    );
}

#[test]
fn the_server_rejects_reversed_partial_and_malformed_intervals() {
    let picker = RangePicker::make("stay");
    assert!(errors(&picker, json!({"stay": "2026-01-05/2026-01-10"})).is_empty());
    assert!(errors(&picker, json!({"stay": "2026-01-05/2026-01-05"})).is_empty());
    assert!(errors(&picker, json!({"stay": ""})).is_empty());
    assert_eq!(
        errors(&picker, json!({"stay": "2026-02-01/2026-01-01"})),
        vec!["The stay start date must not be after the end date".to_string()]
    );
    assert_eq!(
        errors(&picker, json!({"stay": "2026-02-01/"})),
        vec!["The stay field requires both a start and an end date".to_string()]
    );
    for malformed in [
        json!("2026-02-01"),
        json!("2026-02-30/2026-03-01"),
        json!(["a"]),
    ] {
        assert_eq!(
            errors(&picker, json!({"stay": malformed})),
            vec!["The stay field is not a valid date range".to_string()]
        );
    }
    let required = RangePicker::make("stay").required();
    assert_eq!(errors(&required, json!({"stay": ""})).len(), 1);
}

#[test]
fn the_server_enforces_the_declared_bounds() {
    let picker = RangePicker::make("stay")
        .min("2026-01-01")
        .max("2026-06-30");
    assert!(errors(&picker, json!({"stay": "2026-01-01/2026-06-30"})).is_empty());
    assert_eq!(
        errors(&picker, json!({"stay": "2025-12-31/2026-01-02"})),
        vec!["The stay field must not be before 2026-01-01".to_string()]
    );
    assert_eq!(
        errors(&picker, json!({"stay": "2026-06-01/2026-07-01"})),
        vec!["The stay field must not be after 2026-06-30".to_string()]
    );
}

#[test]
fn date_range_parses_and_writes_the_iso_interval() {
    let range = DateRange::parse("2026-01-05/2026-01-10").unwrap();
    assert_eq!(range.start.as_deref(), Some("2026-01-05"));
    assert_eq!(range.end.as_deref(), Some("2026-01-10"));
    assert!(range.is_complete());
    assert_eq!(range.to_value(), "2026-01-05/2026-01-10");
    assert_eq!(DateRange::parse("").unwrap(), DateRange::default());
    assert_eq!(
        DateRange::parse("/2026-01-10").unwrap().to_value(),
        "/2026-01-10"
    );
    assert!(DateRange::parse("2026-1-5/2026-01-10").is_none());
    assert!(DateRange::parse("2026-01-05").is_none());
    assert_eq!(DateRange::new("", "").to_value(), "");
    assert_eq!(DateRange::new("2026-01-05", "").to_value(), "2026-01-05/");
}

#[test]
fn range_presets_resolve_calendar_windows_across_month_and_leap_boundaries() {
    assert_eq!(
        RangePreset::Today
            .resolve_iso("2026-01-01")
            .unwrap()
            .to_value(),
        "2026-01-01/2026-01-01"
    );
    assert_eq!(
        RangePreset::Yesterday
            .resolve_iso("2026-01-01")
            .unwrap()
            .to_value(),
        "2025-12-31/2025-12-31"
    );
    assert_eq!(
        RangePreset::Last7Days
            .resolve_iso("2026-01-05")
            .unwrap()
            .to_value(),
        "2025-12-30/2026-01-05"
    );
    assert_eq!(
        RangePreset::Last30Days
            .resolve_iso("2026-03-10")
            .unwrap()
            .to_value(),
        "2026-02-09/2026-03-10"
    );
    assert_eq!(
        RangePreset::ThisMonth
            .resolve_iso("2024-02-15")
            .unwrap()
            .to_value(),
        "2024-02-01/2024-02-29"
    );
    assert_eq!(
        RangePreset::LastMonth
            .resolve_iso("2024-03-01")
            .unwrap()
            .to_value(),
        "2024-02-01/2024-02-29"
    );
    assert_eq!(
        RangePreset::LastMonth
            .resolve_iso("2026-01-15")
            .unwrap()
            .to_value(),
        "2025-12-01/2025-12-31"
    );
}

#[test]
fn default_presets_render_all_shortcuts_with_inline_clear_and_bound_guards() {
    let html = render_with(
        &RangePicker::make("stay")
            .with_default_presets()
            .reference_date("2026-04-15")
            .min("2026-04-01"),
        json!({"stay": "2026-04-15/2026-04-15"}),
        false,
    );
    assert!(html.contains("data-kxed-range-presets"), "{html}");
    for (key, label) in [
        ("today", "Today"),
        ("yesterday", "Yesterday"),
        ("last_7_days", "Last 7 days"),
        ("last_30_days", "Last 30 days"),
        ("this_month", "This month"),
        ("last_month", "Last month"),
    ] {
        assert!(
            html.contains(&format!("data-kxed-range-preset=\"{key}\"")),
            "{html}"
        );
        assert!(html.contains(label), "{html}");
    }
    assert!(
        html.contains("data-kxed-range-value=\"2026-04-15/2026-04-15\""),
        "{html}"
    );
    assert!(html.contains("aria-pressed=\"true\""), "{html}");
    assert!(html.contains("data-kxed-range-clear"), "{html}");
    let last_month_at = html
        .find("data-kxed-range-preset=\"last_month\"")
        .expect("last_month preset");
    let tag_start = html[..last_month_at].rfind('<').unwrap();
    let tag_end = last_month_at + html[last_month_at..].find('>').unwrap();
    assert!(
        html[tag_start..tag_end].contains(" disabled"),
        "out-of-bounds preset must be disabled"
    );
}
