//! 日期、时间与颜色字段的合同：自定义月历/时间/取色器结构、wire 参数、边界禁用与公历算术。
//! 断言全部基于渲染出的 HTML 与公开 API，检查不产出浏览器原生日期/时间/颜色输入控件。

use super::civil::{CivilDate, days_in_month};
use super::{CalendarLevel, ColorPicker, DatePicker, DateTimePicker, TimePicker};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::{RenderOperation, SchemaComponent, SchemaComponentExt, Viewer, strip_kx_anchors};
use serde_json::{Value, json};
use std::collections::BTreeMap;

mod optimistic;
mod panel;
mod timezone;
mod trigger;

fn render(state: Value, component: impl SchemaComponent) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let html = component.render_schema_to_string(&ctx);
    crate::sdui::csp_subset::assert_csp_subset(&html);
    html
}

fn strings(values: impl IntoIterator<Item = &'static str>) -> Vec<String> {
    values.into_iter().map(str::to_string).collect()
}

#[test]
fn date_picker_defaults_to_custom_calendar_with_presets_and_bounds() {
    let html = render(
        json!({"born": "2026-02-11"}),
        DatePicker::make("born")
            .min("2026-02-05")
            .max("2026-02-20")
            .datalist(strings(["2026-02-06", "2026-02-18"])),
    );
    assert!(html.contains("class=\"kxed-date-picker\""), "{html}");
    assert!(html.contains("type=\"text\""), "{html}");
    assert!(!html.contains("type=\"date\""), "{html}");
    assert!(!html.contains("<datalist"), "{html}");
    assert!(
        html.contains("data-kxed-time-preset=\"2026-02-06\""),
        "{html}"
    );
    assert!(
        html.contains("data-kxed-time-preset=\"2026-02-18\""),
        "{html}"
    );
    assert!(
        html.contains("[&quot;born&quot;,&quot;2026-02-05&quot;]"),
        "{html}"
    );
    assert!(
        !html.contains("[&quot;born&quot;,&quot;2026-02-04&quot;]"),
        "{html}"
    );
    assert!(
        !html.contains("[&quot;born&quot;,&quot;2026-02-21&quot;]"),
        "{html}"
    );
}

#[test]
fn time_picker_renders_custom_columns_presets_and_respects_bounds() {
    let html = render(
        json!({"start": "09:30"}),
        TimePicker::make("start")
            .min("08:00")
            .max("18:00")
            .without_seconds()
            .datalist(strings(["07:30", "09:00", "13:30"])),
    );
    assert!(html.contains("type=\"text\""), "{html}");
    assert!(!html.contains("type=\"time\""), "{html}");
    assert!(!html.contains("<datalist"), "{html}");
    assert!(html.contains("data-livecell-time-picker"), "{html}");
    assert!(html.contains("kxed-time-panel"), "{html}");
    assert!(html.contains("data-kxed-time-part=\"hour\""), "{html}");
    assert!(html.contains("data-kxed-time-part=\"minute\""), "{html}");
    assert!(!html.contains("data-kxed-time-part=\"second\""), "{html}");
    assert!(html.contains("data-kxed-time-preset=\"13:30\""), "{html}");
    // 07:30 早于 min=08:00，对应快捷按钮禁用。
    let preset_start = html
        .find("data-kxed-time-preset=\"07:30\"")
        .expect("preset");
    let tag_start = html[..preset_start].rfind('<').unwrap();
    let tag_end = preset_start + html[preset_start..].find('>').unwrap();
    assert!(html[tag_start..tag_end].contains(" disabled"), "{html}");

    let with_sec = render(json!({}), TimePicker::make("start").with_seconds());
    assert!(
        with_sec.contains("data-kxed-time-part=\"second\""),
        "{with_sec}"
    );
    assert!(
        with_sec.contains("data-kxed-time-seconds=\"true\""),
        "{with_sec}"
    );
}

#[test]
fn empty_datalist_declaration_renders_no_presets_or_datalist() {
    let html = render(
        json!({}),
        TimePicker::make("start").datalist(Vec::<String>::new()),
    );
    assert!(!html.contains("<datalist"), "{html}");
    assert!(!html.contains("kxed-time-presets"), "{html}");
}

#[test]
fn calendar_mode_keeps_the_server_rendered_month_and_wire_actions() {
    let html = render(
        json!({"born": "2026-02-11"}),
        DatePicker::make("born").calendar(),
    );
    assert!(html.contains("class=\"kxed-date-picker\""));
    assert!(html.contains("type=\"text\""));
    assert!(!html.contains("type=\"date\""));
    assert!(html.contains("February 2026"));
    assert!(html.contains("aria-label=\"Previous month\""));
    assert!(html.contains("aria-label=\"Next month\""));
    assert!(!html.contains("January 2026") && !html.contains("March 2026"));
    assert_eq!(html.matches("class=\"kxed-calendar-day\"").count(), 35);
    assert_eq!(html.matches("data-kxed-outside=\"true\"").count(), 7);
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
    assert!(html.contains("data-kxed-date=\"2026-02-11\""));
}

#[test]
fn first_day_of_week_moves_the_leading_days_and_the_header_order() {
    let monday = strip_kx_anchors(&render(
        json!({"born": "2026-02-11"}),
        DatePicker::make("born").first_day_of_week(1_u8),
    ));
    let sunday = strip_kx_anchors(&render(
        json!({"born": "2026-02-11"}),
        DatePicker::make("born").first_day_of_week(7_u8),
    ));
    let outside = "data-kxed-outside=\"true\"";
    assert_eq!(monday.matches(outside).count(), 7);
    assert_eq!(sunday.matches(outside).count(), 0);
    assert!(monday.contains(">Mo</th>"));
    assert!(sunday.contains(">Su</th>"));
}

#[test]
fn calendar_blocks_dates_outside_the_bounds_and_on_the_disabled_list() {
    let html = render(
        json!({"born": "2026-02-11"}),
        DatePicker::make("born")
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

/// 日期时间字段的日格只发日期，展示的时刻只在当前值没有时刻时使用；底部同时带自定义时间选择区。
#[test]
fn picking_a_day_on_a_date_time_field_sends_only_the_date_and_renders_time_section() {
    let html = render(
        json!({"at": "2026-02-11T09:30"}),
        DateTimePicker::make("at"),
    );
    assert!(!html.contains("type=\"datetime-local\""), "{html}");
    assert!(html.contains("data-livecell-click=\"$field.date\""));
    assert!(html.contains("[&quot;at&quot;,&quot;2026-02-20&quot;,&quot;09:30&quot;]"));
    assert!(!html.contains("[&quot;at&quot;,&quot;2026-02-20&quot;]"));
    assert!(html.contains("class=\"kxed-calendar-time\""), "{html}");
    assert!(html.contains("data-kxed-time-mode=\"datetime\""), "{html}");
    let empty = render(json!({}), DateTimePicker::make("at"));
    assert!(empty.contains("&quot;,&quot;00:00&quot;]"));
}

#[test]
fn the_displayed_month_comes_from_wire_state_before_the_field_value() {
    let html = render(
        json!({"born": "2026-02-11", "born:month": "2026-05"}),
        DatePicker::make("born"),
    );
    assert!(html.contains("May 2026"));
    assert_eq!(html.matches("class=\"kxed-calendar-day\"").count(), 35);
    assert_eq!(html.matches("data-kxed-outside=\"true\"").count(), 4);

    let stepped = render(
        json!({"born": "2026-02-11", "born:month": 2026 * 12 + 5}),
        DatePicker::make("born"),
    );
    assert!(stepped.contains("June 2026"), "{stepped}");
    assert_eq!(stepped.matches("data-kxed-outside=\"true\"").count(), 5);
}

#[test]
fn a_valueless_calendar_falls_back_to_the_declared_focus_month() {
    let html = render(
        json!({}),
        DatePicker::make("born").default_focused_date("2030-07-04"),
    );
    assert!(html.contains("July 2030"));
    assert!(!html.contains("aria-selected=\"true\""));
}

#[test]
fn calendar_if_false_still_stays_on_custom_calendar_without_native_input() {
    let html = render(json!({}), DatePicker::make("born").calendar_if(false));
    assert!(!html.contains("type=\"date\""), "{html}");
    assert!(html.contains("kxed-calendar"), "{html}");
}

#[test]
fn month_and_weekday_labels_are_replaceable() {
    let months: Vec<String> = (1..=12).map(|index| format!("M{index}")).collect();
    let weekdays: Vec<String> = (0..7).map(|index| format!("D{index}")).collect();
    let html = render(
        json!({"born": "2026-02-11"}),
        DatePicker::make("born")
            .month_labels(months)
            .weekday_labels(weekdays)
            .first_day_of_week(7_u8),
    );
    assert!(html.contains("M2 2026"));
    assert!(html.contains("><!--kx:t-->D0<!--/kx:t--></th>"));
    assert!(!html.contains("February"));
}

#[test]
fn short_label_lists_fall_back_to_the_builtin_names() {
    let html = render(
        json!({"born": "2026-02-11"}),
        DatePicker::make("born")
            .month_labels(strings(["Jan"]))
            .weekday_labels(strings(["Sun", "Mon"])),
    );
    assert!(html.contains("February 2026"));
    assert!(html.contains("><!--kx:t-->Mo<!--/kx:t--></th>"));
}

#[test]
fn only_date_pickers_close_after_a_date_is_picked_by_default() {
    const CLOSE: &str = "x-on:click=\"close()\"";
    let state = || json!({"born": "2026-02-11", "at": "2026-02-11T09:30"});
    assert!(render(state(), DatePicker::make("born")).contains(CLOSE));
    let kept = DatePicker::make("born").close_on_date_selection_if(false);
    assert!(!render(state(), kept).contains(CLOSE));
    assert!(!render(state(), DateTimePicker::make("at")).contains(CLOSE));
    let closing = DateTimePicker::make("at").close_on_date_selection();
    assert!(render(state(), closing).contains(CLOSE));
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
}

#[test]
fn date_time_picker_with_seconds_renders_custom_calendar_and_seconds_column() {
    let html = render(
        json!({"at": "2026-02-11T09:30:15"}),
        DateTimePicker::make("at")
            .min("2026-02-05T00:00")
            .max("2026-02-20T23:59")
            .with_seconds(),
    );
    assert!(!html.contains("type=\"datetime-local\""), "{html}");
    assert!(html.contains("kxed-calendar"), "{html}");
    assert!(html.contains("data-kxed-time-seconds=\"true\""), "{html}");
    assert!(html.contains("data-kxed-time-part=\"second\""), "{html}");
}

#[test]
fn color_picker_renders_custom_popover_without_native_color_input() {
    let html = render(
        json!({"tint": "#228be6"}),
        ColorPicker::make("tint").label("Brand"),
    );
    assert!(!html.contains("type=\"color\""), "{html}");
    assert!(html.contains("type=\"text\""), "{html}");
    assert!(html.contains("data-livecell-color-picker"), "{html}");
    assert!(html.contains("kxed-color-popover"), "{html}");
    assert!(html.contains("kxed-color-saturation"), "{html}");
    assert!(html.contains("kxed-color-hue"), "{html}");
    assert_eq!(
        html.matches("class=\"kxed-color-swatch-item\"").count(),
        14,
        "{html}"
    );
    assert!(html.contains("value=\"#228be6\""), "{html}");
    assert!(html.contains("background-color:#228be6"), "{html}");
    assert!(
        html.contains("aria-valuetext=\"Saturation 85%, brightness 90%\""),
        "{html}"
    );
    assert!(
        html.contains("data-kxed-valuetext=\"Saturation {s}%, brightness {v}%\""),
        "{html}"
    );
    assert!(html.contains("aria-valuetext=\"208°\""), "{html}");
    assert!(html.contains("role=\"listbox\""), "{html}");
    assert_eq!(html.matches("aria-selected=\"true\"").count(), 1, "{html}");
}
