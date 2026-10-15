//! 日期时间字段的合同：原生模式的属性面、月历模式的结构与 wire 参数、公历算术。
//! 断言全部基于渲染出的 HTML 与公开 API。

use super::civil::{days_in_month, CivilDate, CivilMonth};
use super::{DatePicker, DateTimePicker, TimePicker};
use crate::schema::ClosureCtx;
use crate::{RenderOperation, SchemaComponent, Viewer};
use serde_json::{json, Value};
use std::collections::BTreeMap;

mod panel;

fn render(state: Value, component: impl SchemaComponent) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let html = component.render_schema(&ctx).into_string();
    crate::csp_subset::assert_csp_subset(&html);
    html
}

fn strings(values: impl IntoIterator<Item = &'static str>) -> Vec<String> {
    values.into_iter().map(str::to_string).collect()
}

#[test]
fn native_date_picker_carries_bounds_step_and_datalist() {
    let html = render(
        json!({}),
        DatePicker::make("born")
            .min("2020-01-01")
            .max("2030-12-31")
            .step("7")
            .datalist(strings(["2026-01-01", "2026-07-01"])),
    );
    assert!(html.contains("type=\"date\""));
    assert!(html.contains("min=\"2020-01-01\""));
    assert!(html.contains("max=\"2030-12-31\""));
    assert!(html.contains("step=\"7\""));
    assert!(html.contains("list=\"born-options\""));
    assert!(html.contains("<datalist id=\"born-options\">"));
    assert!(html.contains("<option value=\"2026-07-01\">"));
}

#[test]
fn time_picker_drops_seconds_and_keeps_native_control() {
    let html = render(
        json!({}),
        TimePicker::make("start")
            .without_seconds()
            .datalist(strings(["09:00", "13:30"])),
    );
    assert!(html.contains("type=\"time\""));
    assert!(html.contains("step=\"60\""));
    assert!(html.contains("list=\"start-options\""));
    assert!(html.contains("<option value=\"13:30\">"));
}

#[test]
fn empty_datalist_declaration_renders_no_list_binding() {
    let html = render(
        json!({}),
        TimePicker::make("start").datalist(Vec::<String>::new()),
    );
    assert!(!html.contains("<datalist"));
    assert!(!html.contains("list=\"start-options\""));
}

#[test]
fn calendar_mode_replaces_the_native_control_with_a_server_rendered_month() {
    let html = render(
        json!({"born": "2026-02-11"}),
        DatePicker::make("born").calendar(),
    );
    assert!(html.contains("class=\"kxed-date-picker\""));
    assert!(html.contains("type=\"text\""));
    assert!(!html.contains("type=\"date\""));
    assert!(html.contains("February 2026"));
    assert!(html.contains("January 2026"));
    assert!(html.contains("March 2026"));
    assert_eq!(html.matches("class=\"kxed-calendar-day\"").count(), 28);
    assert!(html.contains("data-livecell-click=\"$field.prev\""));
    assert!(html.contains("data-livecell-click=\"$field.next\""));
    assert_eq!(
        html.matches("data-livecell-params=\"[&quot;born:month&quot;]\"")
            .count(),
        2
    );
    assert!(html.contains("data-livecell-params=\"[&quot;born&quot;,&quot;2026-02-11&quot;]\""));
    assert!(html.contains("aria-selected=\"true\""));
    assert!(html.contains("data-livecell-click=\"$field.select\""));
}

#[test]
fn first_day_of_week_moves_the_leading_blanks_and_the_header_order() {
    let monday = render(
        json!({"born": "2026-02-11"}),
        DatePicker::make("born").calendar().first_day_of_week(1_u8),
    );
    let sunday = render(
        json!({"born": "2026-02-11"}),
        DatePicker::make("born").calendar().first_day_of_week(7_u8),
    );
    let blank = "<td class=\"kxed-calendar-cell\"></td>";
    assert_eq!(monday.matches(blank).count(), 7);
    assert_eq!(sunday.matches(blank).count(), 0);
    assert!(monday.contains(">Mon</th>"));
    assert!(sunday.contains(">Sun</th>"));
}

#[test]
fn calendar_blocks_dates_outside_the_bounds_and_on_the_disabled_list() {
    let html = render(
        json!({"born": "2026-02-11"}),
        DatePicker::make("born")
            .calendar()
            .min("2026-02-05")
            .max("2026-02-20")
            .disabled_dates(strings(["2026-02-10"])),
    );
    assert!(!html.contains("min=\"2026-02-05\""));
    assert!(html.contains("[&quot;born&quot;,&quot;2026-02-05&quot;]"));
    assert!(!html.contains("[&quot;born&quot;,&quot;2026-02-04&quot;]"));
    assert!(!html.contains("[&quot;born&quot;,&quot;2026-02-10&quot;]"));
    assert!(!html.contains("[&quot;born&quot;,&quot;2026-02-21&quot;]"));
}

/// 日期时间字段的日格只发日期，展示的时刻只作兜底：时刻由服务端取应用那一刻的值。
#[test]
fn picking_a_day_on_a_date_time_field_sends_only_the_date() {
    let html = render(
        json!({"at": "2026-02-11T09:30"}),
        DateTimePicker::make("at").calendar(),
    );
    assert!(html.contains("data-livecell-click=\"$field.date\""));
    assert!(html.contains("[&quot;at&quot;,&quot;2026-02-20&quot;,&quot;09:30&quot;]"));
    assert!(!html.contains("[&quot;at&quot;,&quot;2026-02-20&quot;]"));
    let empty = render(json!({}), DateTimePicker::make("at").calendar());
    assert!(empty.contains("&quot;,&quot;00:00&quot;]"));
}

#[test]
fn the_displayed_month_comes_from_wire_state_before_the_field_value() {
    let html = render(
        json!({"born": "2026-02-11", "born:month": "2026-05"}),
        DatePicker::make("born").calendar(),
    );
    assert!(html.contains("May 2026"));
    assert!(html.contains("April 2026"));
    assert_eq!(html.matches("class=\"kxed-calendar-day\"").count(), 31);

    // `$field.next` / `$field.prev` 写回的是月序号，2026-06 即 2026 × 12 + 5。
    let stepped = render(
        json!({"born": "2026-02-11", "born:month": 2026 * 12 + 5}),
        DatePicker::make("born").calendar(),
    );
    assert!(stepped.contains("June 2026"), "{stepped}");
    assert_eq!(stepped.matches("class=\"kxed-calendar-day\"").count(), 30);
}

#[test]
fn a_valueless_calendar_falls_back_to_the_declared_focus_month() {
    let html = render(
        json!({}),
        DatePicker::make("born")
            .calendar()
            .default_focused_date("2030-07-04"),
    );
    assert!(html.contains("July 2030"));
    assert!(!html.contains("aria-selected=\"true\""));
}

#[test]
fn time_fields_have_no_calendar_mode() {
    let html = render(json!({}), TimePicker::make("start").calendar());
    assert!(html.contains("type=\"time\""));
    assert!(!html.contains("kxed-calendar"));
}

#[test]
fn month_and_weekday_labels_are_replaceable() {
    let months: Vec<String> = (1..=12).map(|index| format!("M{index}")).collect();
    let weekdays: Vec<String> = (0..7).map(|index| format!("D{index}")).collect();
    let html = render(
        json!({"born": "2026-02-11"}),
        DatePicker::make("born")
            .calendar()
            .month_labels(months)
            .weekday_labels(weekdays)
            .first_day_of_week(7_u8),
    );
    assert!(html.contains("M2 2026"));
    assert!(html.contains(">D0</th>"));
    assert!(!html.contains("February"));
}

#[test]
fn short_label_lists_fall_back_to_the_builtin_names() {
    let html = render(
        json!({"born": "2026-02-11"}),
        DatePicker::make("born")
            .calendar()
            .month_labels(strings(["Jan"]))
            .weekday_labels(strings(["Sun", "Mon"])),
    );
    assert!(html.contains("February 2026"));
    assert!(html.contains(">Mon</th>"));
}

#[test]
fn close_on_date_selection_is_opt_in() {
    let default = render(
        json!({"born": "2026-02-11"}),
        DatePicker::make("born").calendar(),
    );
    let closing = render(
        json!({"born": "2026-02-11"}),
        DatePicker::make("born")
            .calendar()
            .close_on_date_selection(),
    );
    assert!(!default.contains("x-on:click=\"open = false\""));
    assert!(closing.contains("x-on:click=\"open = false\""));
}

#[test]
fn civil_arithmetic_matches_the_gregorian_calendar() {
    assert_eq!(days_in_month(2024, 2), 29);
    assert_eq!(days_in_month(1900, 2), 28);
    assert_eq!(days_in_month(2000, 2), 29);
    assert_eq!(days_in_month(2026, 4), 30);
    assert_eq!(CivilDate::parse("2026-02-01").unwrap().weekday(), 0);
    assert_eq!(CivilDate::parse("2026-02-11T09:30").unwrap().weekday(), 3);
    assert!(CivilDate::parse("2026-02-30").is_none());
    assert!(CivilDate::parse("2026-13-01").is_none());
    assert!(CivilDate::parse("not-a-date").is_none());
    assert_eq!(
        CivilMonth::parse("2026-01").unwrap().shift(-1).iso(),
        "2025-12"
    );
    assert_eq!(
        CivilMonth::parse("2026-12-31").unwrap().shift(1).iso(),
        "2027-01"
    );
    assert_eq!(CivilMonth::new(1, 1).unwrap().shift(-5).iso(), "0001-01");
}

#[test]
fn native_date_time_picker_carries_bounds_and_second_precision() {
    let html = render(
        json!({}),
        DateTimePicker::make("at")
            .min("2026-01-01T00:00")
            .max("2026-12-31T23:59")
            .with_seconds(),
    );
    assert!(html.contains("type=\"datetime-local\""), "{html}");
    assert!(html.contains("min=\"2026-01-01T00:00\""), "{html}");
    assert!(html.contains("max=\"2026-12-31T23:59\""), "{html}");
    assert!(html.contains("step=\"1\""), "{html}");
    assert!(!html.contains("kxed-calendar"), "{html}");
}

#[test]
fn calendar_mode_keeps_the_iso_shape_on_the_keyboard_path() {
    let html = render(
        json!({"born": "2026-02-11"}),
        DatePicker::make("born").calendar().min("2026-02-05"),
    );
    assert!(html.contains("pattern=\"\\d{4}-\\d{2}-\\d{2}\""), "{html}");
    assert!(html.contains("placeholder=\"YYYY-MM-DD\""), "{html}");
    assert!(html.contains("autocomplete=\"off\""), "{html}");
    assert!(html.contains("value=\"2026-02-11\""), "{html}");
    // 月历模式下 min 只决定哪些日格可点，不写进 input。
    assert!(!html.contains("min=\"2026-02-05\""), "{html}");
}
