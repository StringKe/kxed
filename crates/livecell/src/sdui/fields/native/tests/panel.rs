//! 月、年面板的合同：`level` 决定字段值粒度与首屏面板，面板切换与翻页都是写 `{name}:month` 的整值。

use super::super::level::{parse_bound, CalendarLevel, PanelView};
use super::super::DatePicker;
use crate::sdui::schema::ClosureCtx;
use crate::sdui::{RenderOperation, SchemaComponent, SchemaComponentExt, Viewer};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn render(state: Value, component: impl SchemaComponent) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    component.render_schema_to_string(&ctx)
}

fn params(values: &[&str]) -> String {
    let quoted: Vec<String> = values
        .iter()
        .map(|value| format!("&quot;{value}&quot;"))
        .collect();
    format!("[{}]", quoted.join(","))
}

#[test]
fn month_level_picks_year_month_values_from_a_month_panel() {
    let html = render(
        json!({"period": "2026-03"}),
        DatePicker::make("period").level(CalendarLevel::Month),
    );
    assert!(html.contains("data-kxed-calendar-view=\"month\""), "{html}");
    assert!(html.contains("type=\"text\""), "{html}");
    assert!(html.contains("placeholder=\"Select month\""), "{html}");
    assert!(html.contains("pattern=\"\\d{4}-\\d{2}\""), "{html}");
    assert_eq!(html.matches("kxed-calendar-period\"").count(), 12, "{html}");
    assert_eq!(html.matches("aria-selected=\"true\"").count(), 1, "{html}");
    assert!(html.contains(&params(&["period", "2026-03"])), "{html}");
    assert!(html.contains(&params(&["period", "2026-12"])), "{html}");
    assert!(
        html.contains(&params(&["period:month", "month:2025"])),
        "{html}"
    );
    assert!(
        html.contains(&params(&["period:month", "month:2027"])),
        "{html}"
    );
    assert!(
        html.contains(&params(&["period:month", "year:2026"])),
        "{html}"
    );
    assert!(!html.contains("$field.prev"), "{html}");
}

#[test]
fn year_level_picks_a_year_from_a_decade_page() {
    let html = render(
        json!({"founded": "2024"}),
        DatePicker::make("founded").level(CalendarLevel::Year),
    );
    assert!(html.contains("data-kxed-calendar-view=\"year\""), "{html}");
    assert!(html.contains("placeholder=\"Select year\""), "{html}");
    assert!(html.contains(">2020-2029<"), "{html}");
    assert_eq!(html.matches("kxed-calendar-period\"").count(), 12, "{html}");
    assert_eq!(
        html.matches("data-kxed-outside=\"true\"").count(),
        2,
        "{html}"
    );
    assert!(html.contains(&params(&["founded", "2024"])), "{html}");
    assert!(html.contains(&params(&["founded", "2019"])), "{html}");
    assert!(
        html.contains(&params(&["founded:month", "year:2010"])),
        "{html}"
    );
    assert!(
        html.contains(&params(&["founded:month", "year:2030"])),
        "{html}"
    );
    assert!(!html.contains("month:"), "{html}");
}

#[test]
fn a_day_calendar_climbs_to_months_and_years_and_drills_back() {
    let days = render(
        json!({"born": "2026-02-11"}),
        DatePicker::make("born").calendar(),
    );
    assert!(days.contains("data-kxed-calendar-view=\"day\""), "{days}");
    assert!(
        days.contains(&params(&["born:month", "month:2026"])),
        "{days}"
    );
    assert!(
        days.contains("<!--kx:b:3--><!--kx:t-->Choose month<!--/kx:t--><!--/kx:b:3--></span>"),
        "{days}"
    );
    assert!(days.contains("kxed-calendar-title-tooltip"), "{days}");
    assert!(!days.contains(" title="), "{days}");

    let months = render(
        json!({"born": "2026-02-11", "born:month": "month:2026"}),
        DatePicker::make("born").calendar(),
    );
    assert!(
        months.contains("data-kxed-calendar-view=\"month\""),
        "{months}"
    );
    // 日粒度字段在月面板上不选值：月格写回月序号，回到那个月的日面板。
    assert!(
        months.contains("[&quot;born:month&quot;,24316]"),
        "{months}"
    );
    assert!(!months.contains(&params(&["born", "2026-05"])), "{months}");
    assert_eq!(
        months.matches("aria-selected=\"true\"").count(),
        1,
        "{months}"
    );

    let years = render(
        json!({"born": "2026-02-11", "born:month": "year:2026"}),
        DatePicker::make("born").calendar(),
    );
    assert!(
        years.contains(&params(&["born:month", "month:2024"])),
        "{years}"
    );

    let back = render(
        json!({"born": "2026-02-11", "born:month": 24316}),
        DatePicker::make("born").calendar(),
    );
    assert!(back.contains("May 2026"), "{back}");
    assert!(
        back.contains("data-livecell-click=\"$field.next\""),
        "{back}"
    );
}

#[test]
fn calendars_on_one_page_describe_their_titles_with_distinct_ids() {
    let id = |name: &str| {
        let html = render(json!({}), DatePicker::make(name).calendar());
        let start = html.find("aria-describedby=\"").expect("title tooltip") + 18;
        html[start..start + html[start..].find('"').unwrap()].to_string()
    };
    assert_ne!(id("due_sm"), id("due_md"));
}

#[test]
fn month_and_year_bounds_disable_whole_periods() {
    let months = render(
        json!({"period": "2026-05"}),
        DatePicker::make("period")
            .level(CalendarLevel::Month)
            .min("2026-03")
            .max("2026-10"),
    );
    assert!(
        !months.contains(&params(&["period", "2026-02"])),
        "{months}"
    );
    assert!(months.contains(&params(&["period", "2026-03"])), "{months}");
    assert!(months.contains(&params(&["period", "2026-10"])), "{months}");
    assert!(
        !months.contains(&params(&["period", "2026-11"])),
        "{months}"
    );

    let years = render(
        json!({}),
        DatePicker::make("founded")
            .level(CalendarLevel::Year)
            .default_focused_date("2024")
            .max("2025-06-30"),
    );
    assert!(years.contains(&params(&["founded", "2025"])), "{years}");
    assert!(!years.contains(&params(&["founded", "2026"])), "{years}");
}

#[test]
fn a_finer_panel_in_the_store_collapses_to_the_field_level() {
    let html = render(
        json!({"founded": "2024", "founded:month": 24316}),
        DatePicker::make("founded").level(CalendarLevel::Year),
    );
    assert!(html.contains("data-kxed-calendar-view=\"year\""), "{html}");
    assert!(html.contains(">2020-2029<"), "{html}");
}

#[test]
fn period_navigation_labels_are_replaceable() {
    let html = render(
        json!({"period": "2026-03"}),
        DatePicker::make("period")
            .level(CalendarLevel::Month)
            .previous_year_label("Earlier year")
            .next_year_label("Later year")
            .year_view_label("Pick a year"),
    );
    assert!(html.contains("aria-label=\"Earlier year\""), "{html}");
    assert!(html.contains("aria-label=\"Later year\""), "{html}");
    assert!(
        html.contains("<!--kx:b:3--><!--kx:t-->Pick a year<!--/kx:t--><!--/kx:b:3--></span>"),
        "{html}"
    );
    assert!(!html.contains(" title="), "{html}");
}

/// 禁用与只读的字段打不开日历：触发键带 `disabled`，可编辑的字段照常能点。
#[test]
fn a_locked_picker_disables_its_calendar_trigger() {
    let trigger = |picker: DatePicker| {
        let html = render(json!({}), picker);
        let start = html.find("class=\"kxed-date-trigger\"").expect("trigger");
        let end = start + html[start..].find('>').expect("trigger tag closes");
        html[start..end].to_owned()
    };
    assert!(!trigger(DatePicker::make("due").calendar()).contains(" disabled"));
    for locked in [
        DatePicker::make("due").calendar().readonly(),
        DatePicker::make("due").calendar().disabled(),
    ] {
        let tag = trigger(locked);
        assert!(tag.contains(" disabled"), "{tag}");
    }
}

/// 聚焦或点击输入框即展开月历；只读字段打不开，点外面或按 Esc 收起。
#[test]
fn focusing_the_input_opens_the_calendar_unless_the_field_is_locked() {
    let open = render(json!({}), DatePicker::make("due").calendar());
    assert!(open.contains("x-on:focus=\"open = true\""), "{open}");
    assert!(
        open.contains("x-on:click.outside=\"open = false\""),
        "{open}"
    );
    assert!(
        open.contains("x-on:keydown.escape=\"escape($event)\""),
        "{open}"
    );
    let locked = render(json!({}), DatePicker::make("due").calendar().readonly());
    assert!(!locked.contains("x-on:focus=\""), "{locked}");
}

#[test]
fn levels_parse_their_own_shape_and_bounds_widen_to_the_period() {
    assert!(CalendarLevel::Month.parse("2026-03").is_some());
    assert!(CalendarLevel::Month.parse("2026-03-01").is_none());
    assert!(CalendarLevel::Year.parse("2026").is_some());
    assert!(CalendarLevel::Year.parse("2026-03").is_none());
    assert_eq!(parse_bound("2026-02", true).unwrap().day, 28);
    assert_eq!(parse_bound("2026-02", false).unwrap().day, 1);
    assert_eq!(parse_bound("2024", true).unwrap().iso(), "2024-12-31");
    assert_eq!(
        PanelView::read(&json!("month:2026")),
        Some(PanelView::Months(2026))
    );
    assert_eq!(PanelView::read(&json!("year:0000")), None);
    assert!(matches!(
        PanelView::read(&json!("2026-05")),
        Some(PanelView::Days(_))
    ));
}
