//! 日期一族输入框的合同：整个输入框是打开浮层的按钮，显示格式化文字，真实值在隐藏载体里；每组格子只有一个 Tab 停靠点。

use super::super::picker_input::tab_stop;
use super::{render, strip_kx_anchors};
use crate::sdui::{CalendarLevel, DatePicker, DateTimePicker, RangePicker, TimePicker};
use serde_json::json;

/// 触发按钮从开标签到 `</button>` 的整段，去掉增量更新锚点。
pub(super) fn trigger(html: &str) -> String {
    let class = html
        .find("kxed-date-input\"")
        .unwrap_or_else(|| panic!("no date trigger: {html}"));
    let start = html[..class].rfind("<button").expect("trigger is a button");
    strip_kx_anchors(&html[start..start + html[start..].find("</button>").unwrap()])
}

fn tag<'a>(html: &'a str, marker: &str) -> &'a str {
    let at = html
        .find(marker)
        .unwrap_or_else(|| panic!("no {marker}: {html}"));
    let start = html[..at].rfind('<').unwrap();
    &html[start..at + html[at..].find('>').unwrap()]
}

/// 渲染结果里带 `marker` 且 `tabindex="0"` 的开标签数。
fn stops(html: &str, marker: &str) -> usize {
    html.split('<')
        .map(|tag| tag.split('>').next().unwrap_or(tag))
        .filter(|tag| tag.contains(marker) && tag.contains("tabindex=\"0\""))
        .count()
}

#[test]
fn required_triggers_point_at_a_hidden_note_instead_of_aria_required() {
    for html in [
        render(
            json!({}),
            DatePicker::make("born").helper_text("h").required(),
        ),
        render(
            json!({}),
            TimePicker::make("born").helper_text("h").required(),
        ),
        render(
            json!({}),
            RangePicker::make("born").helper_text("h").required(),
        ),
    ] {
        let button = trigger(&html);
        assert!(!button.contains("aria-required"), "{button}");
        assert!(
            button.contains("aria-describedby=\"born-helper born-required\""),
            "{button}"
        );
        assert!(html.contains("id=\"born-required\""), "{html}");
    }
}

#[test]
fn the_date_input_is_a_button_with_formatted_text_and_a_hidden_carrier() {
    let html = render(
        json!({"born": "2026-02-11"}),
        DatePicker::make("born").min("2026-02-05").required(),
    );
    let button = trigger(&html);
    assert!(button.starts_with("<button"), "{button}");
    for attr in [
        "id=\"born\"",
        "type=\"button\"",
        "aria-haspopup=\"dialog\"",
        "aria-controls=\"born-calendar\"",
        "x-on:click=\"toggle()\"",
        "x-bind:aria-expanded=\"open\"",
        "data-livecell-selected-label=\"born\"",
    ] {
        assert!(button.contains(attr), "{attr}: {button}");
    }
    assert!(button.contains(">2026-02-11<"), "{button}");
    for attr in [
        " placeholder=",
        "pattern=",
        "min=",
        " required",
        "x-on:focus",
    ] {
        assert!(!button.contains(attr), "{attr}: {button}");
    }
    let carrier = tag(&html, "data-kxed-carrier");
    for attr in [
        "id=\"born-value\"",
        "name=\"born\"",
        "value=\"2026-02-11\"",
        " hidden",
    ] {
        assert!(carrier.contains(attr), "{attr}: {carrier}");
    }
    assert!(!html.contains("kxed-date-trigger"), "{html}");

    let empty = render(json!({}), DatePicker::make("born"));
    assert!(
        trigger(&empty).contains("kxed-date-input-placeholder\">Select date<"),
        "{empty}"
    );
    let month = render(
        json!({}),
        DatePicker::make("period").level(CalendarLevel::Month),
    );
    assert!(trigger(&month).contains(">Select month<"), "{month}");
}

#[test]
fn date_time_text_uses_the_server_time_format_while_the_carrier_keeps_iso() {
    let html = render(
        json!({"at": "2026-02-11T09:30:15"}),
        DateTimePicker::make("at").with_seconds(),
    );
    assert!(trigger(&html).contains(">2026-02-11 09:30:15<"), "{html}");
    assert!(
        tag(&html, "data-kxed-carrier").contains("value=\"2026-02-11T09:30:15\""),
        "{html}"
    );
    let time = render(json!({"t": "09:30"}), TimePicker::make("t"));
    let button = trigger(&time);
    assert!(button.contains(">09:30<"), "{button}");
    assert!(
        button.contains("aria-controls=\"t-time-panel\""),
        "{button}"
    );
}

/// 只读不换外观也打不开，禁用由按钮的 `disabled` 呈现。
#[test]
fn readonly_and_disabled_triggers_do_not_open() {
    let editable = render(json!({}), DatePicker::make("due"));
    assert!(!trigger(&editable).contains(" disabled"), "{editable}");
    let readonly = render(
        json!({"due": "2026-02-11"}),
        DatePicker::make("due").readonly(),
    );
    let button = trigger(&readonly);
    assert!(!button.contains("x-on:click"), "{button}");
    assert!(button.contains("data-kxed-readonly=\"true\""), "{button}");
    assert!(!button.contains(" disabled"), "{button}");
    let disabled = render(json!({}), DatePicker::make("due").disabled());
    let button = trigger(&disabled);
    assert!(!button.contains("x-on:click"), "{button}");
    assert!(button.contains(" disabled"), "{button}");
    assert!(!button.contains("data-kxed-readonly"), "{button}");
}

#[test]
fn clearable_single_pickers_offer_a_named_button_only_with_an_editable_value() {
    let state = json!({"at": "2026-02-11"});
    let marker = "data-kxed-temporal-clear";
    for html in [
        render(state.clone(), DatePicker::make("at").clearable()),
        render(state.clone(), DateTimePicker::make("at").clearable()),
        render(json!({"at": "09:30"}), TimePicker::make("at").clearable()),
    ] {
        let clear = tag(&html, marker);
        assert!(clear.starts_with("<button"), "{clear}");
        assert!(clear.contains("aria-label=\"Clear\""), "{clear}");
        assert!(
            clear.contains("data-livecell-params=\"[&quot;at&quot;,&quot;&quot;]\""),
            "{clear}"
        );
        assert!(!clear.contains("tabindex=\"-1\""), "{clear}");
        assert!(html.find(marker) < html.find("data-kxed-carrier"), "{html}");
    }
    for html in [
        render(json!({}), DatePicker::make("at").clearable()),
        render(state.clone(), DatePicker::make("at")),
        render(state.clone(), DatePicker::make("at").clearable().readonly()),
        render(state, DatePicker::make("at").clearable().disabled()),
    ] {
        assert!(!html.contains(marker), "{html}");
    }
}

#[test]
fn every_grid_holds_exactly_one_tab_stop() {
    let days = render(json!({"born": "2026-02-11"}), DatePicker::make("born"));
    assert_eq!(stops(&days, "kxed-calendar-day"), 1, "{days}");
    assert!(
        tag(&days, "data-livecell-label=\"2026-02-11\"").contains("tabindex=\"0\""),
        "{days}"
    );
    let months = render(
        json!({"period": "2026-03"}),
        DatePicker::make("period").level(CalendarLevel::Month),
    );
    assert_eq!(stops(&months, "kxed-calendar-period"), 1, "{months}");
    let years = render(
        json!({"founded": "2024"}),
        DatePicker::make("founded").level(CalendarLevel::Year),
    );
    assert_eq!(stops(&years, "kxed-calendar-period"), 1, "{years}");
    let range = render(
        json!({"stay": "2026-01-05/2026-01-10"}),
        RangePicker::make("stay"),
    );
    assert_eq!(stops(&range, "data-kxed-range-date"), 1, "{range}");
    assert!(
        tag(&range, "data-kxed-range-date=\"2026-01-05\"").contains("tabindex=\"0\""),
        "{range}"
    );
    let open = render(json!({}), RangePicker::make("stay"));
    assert_eq!(stops(&open, "data-kxed-range-date"), 1, "{open}");
    let time = render(
        json!({"t": "09:30:15"}),
        TimePicker::make("t").with_seconds(),
    );
    assert_eq!(stops(&time, "data-kxed-time-part=\"hour\""), 1, "{time}");
    assert_eq!(stops(&time, "data-kxed-time-part=\"minute\""), 1, "{time}");
    assert_eq!(stops(&time, "data-kxed-time-part=\"second\""), 1, "{time}");
}

/// 面板之外没有查看者时区：服务端标一个今天，不写 `data-kxed-today-zone`，每个日格带 `data-kxed-day` 供浏览器按本地时区改标。
#[test]
fn the_calendar_marks_today_once_and_leaves_the_zone_to_the_browser() {
    let today = super::super::civil::today().iso();
    let days = render(json!({"born": today}), DatePicker::make("born"));
    assert_eq!(days.matches("data-today=\"true\"").count(), 1, "{days}");
    assert!(
        days.contains(&format!("data-kxed-day=\"{today}\"")),
        "{days}"
    );
    assert!(!days.contains("data-kxed-today-zone"), "{days}");
    let range = render(json!({"stay": [today, today]}), RangePicker::make("stay"));
    assert_eq!(range.matches("data-today=\"true\"").count(), 1, "{range}");
    assert!(
        range.contains(&format!("data-kxed-day=\"{today}\"")),
        "{range}"
    );
    assert!(!range.contains("data-kxed-today-zone"), "{range}");
}

#[test]
fn triggers_are_named_by_label_and_value_and_open_named_dialogs() {
    for (html, name) in [
        (render(json!({}), DatePicker::make("born")), "born"),
        (render(json!({}), DateTimePicker::make("born")), "born"),
        (render(json!({}), TimePicker::make("born")), "born"),
        (render(json!({}), RangePicker::make("born")), "born"),
    ] {
        let button = trigger(&html);
        let labelled = format!("aria-labelledby=\"{name}-label {name}-text\"");
        assert!(button.contains(&labelled), "{button}");
        assert!(button.contains(&format!("id=\"{name}-text\"")), "{button}");
        let dialog = tag(&html, "role=\"dialog\"");
        assert!(
            dialog.contains(&format!("aria-labelledby=\"{name}-label\"")),
            "{dialog}"
        );
    }
}

#[test]
fn calendar_cells_carry_selection_and_time_columns_are_named_listboxes() {
    let days = render(json!({"born": "2026-02-11"}), DatePicker::make("born"));
    assert!(tag(&days, "role=\"grid\"").starts_with("<table"), "{days}");
    assert!(
        tag(&days, "aria-selected=\"true\"").starts_with("<td"),
        "{days}"
    );
    assert_eq!(days.matches("aria-selected=\"true\"").count(), 1, "{days}");
    let time = render(
        json!({"t": "09:30:15"}),
        TimePicker::make("t").with_seconds(),
    );
    for label in ["Hours", "Minutes", "Seconds"] {
        let column = tag(&time, &format!("aria-label=\"{label}\""));
        assert!(column.contains("role=\"listbox\""), "{column}");
    }
    let hour = tag(&time, "data-kxed-time-value=\"09\"");
    assert!(hour.contains("role=\"option\""), "{hour}");
}

#[test]
fn the_tab_stop_prefers_selected_then_today_then_the_first_available_cell() {
    let cells = [(1, true), (2, false), (3, false), (4, true)];
    assert_eq!(tab_stop(cells, Some(3), Some(2)), Some(3));
    assert_eq!(tab_stop(cells, Some(4), Some(2)), Some(2));
    assert_eq!(tab_stop(cells, None, Some(1)), Some(2));
    assert_eq!(tab_stop(cells, None, None), Some(2));
    assert_eq!(tab_stop([(1, true)], Some(1), None), None);
}
