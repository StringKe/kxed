//! RangePicker 的合同：两端控件与载体的属性面、两端互相收紧的边界、清空按钮与服务端区间规则。

use super::{DateRange, RangePicker};
use crate::sdui::schema::{ClosureCtx, Validator};
use crate::sdui::{RenderOperation, Viewer};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn render_with(field: &RangePicker, state: Value, restore: bool) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, restore);
    field.render_with_context(&ctx).into_string()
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

#[test]
fn two_date_controls_edit_one_carrier_that_holds_the_interval() {
    let html = render_with(
        &RangePicker::make("stay").label("Stay"),
        json!({"stay": "2026-01-05/2026-01-10"}),
        true,
    );
    assert!(html.contains("data-livecell-date-range"), "{html}");
    let start = input(&html, "data-kxed-range-part=\"start\"");
    let end = input(&html, "data-kxed-range-part=\"end\"");
    let carrier = input(&html, "data-kxed-carrier");
    assert!(start.contains("id=\"stay\""), "{start}");
    assert!(start.contains("type=\"date\""), "{start}");
    assert!(start.contains("value=\"2026-01-05\""), "{start}");
    assert!(start.contains("max=\"2026-01-10\""), "{start}");
    assert!(start.contains("aria-label=\"Start date\""), "{start}");
    assert!(end.contains("id=\"stay-end\""), "{end}");
    assert!(end.contains("min=\"2026-01-05\""), "{end}");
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
fn declared_bounds_reach_both_controls_and_the_browser_plugin() {
    let html = render_with(
        &RangePicker::make("stay")
            .min("2026-01-01")
            .max("2026-12-31"),
        json!({}),
        false,
    );
    let start = input(&html, "data-kxed-range-part=\"start\"");
    let end = input(&html, "data-kxed-range-part=\"end\"");
    assert!(start.contains("min=\"2026-01-01\""), "{start}");
    assert!(start.contains("max=\"2026-12-31\""), "{start}");
    assert!(end.contains("min=\"2026-01-01\""), "{end}");
    assert!(end.contains("max=\"2026-12-31\""), "{end}");
    assert!(
        html.contains("data-kxed-range-min=\"2026-01-01\""),
        "{html}"
    );
    assert!(
        html.contains("data-kxed-range-max=\"2026-12-31\""),
        "{html}"
    );
    let carrier = input(&html, "data-kxed-carrier");
    assert!(carrier.contains("value=\"\""), "{carrier}");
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
