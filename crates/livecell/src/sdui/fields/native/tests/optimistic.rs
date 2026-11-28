//! 月历选日的本地先行合同：日格带服务端格式化的显示文字，输入框承接 selected-label，翻页仍走往返。

use super::render;
use crate::sdui::{DatePicker, DateTimePicker};
use serde_json::json;

#[test]
fn day_cells_carry_the_display_text_and_the_input_is_the_selected_label() {
    let html = render(
        json!({"born": "2026-02-11"}),
        DatePicker::make("born").calendar(),
    );
    assert_eq!(
        html.matches("data-livecell-label=\"2026-02-").count(),
        28,
        "{html}"
    );
    assert!(
        html.contains("data-livecell-label=\"2026-02-20\""),
        "{html}"
    );
    assert!(
        html.contains("data-livecell-selected-label=\"born\""),
        "{html}"
    );
}

#[test]
fn month_navigation_stays_a_round_trip() {
    let html = render(
        json!({"period": "2026-03"}),
        DatePicker::make("period").level(crate::sdui::CalendarLevel::Month),
    );
    assert_eq!(
        html.matches("data-livecell-optimistic=\"false\"").count(),
        3,
        "{html}"
    );
    assert!(html.contains("data-livecell-label=\"2026-12\""), "{html}");
}

#[test]
fn a_date_time_day_keeps_the_rendered_time_in_its_label_and_leaves_the_input_to_the_carrier_write()
{
    let html = render(
        json!({"at": "2026-02-11T09:30"}),
        DateTimePicker::make("at").calendar(),
    );
    assert!(
        html.contains("data-livecell-label=\"2026-02-20T09:30\""),
        "{html}"
    );
    assert!(!html.contains("data-livecell-selected-label"), "{html}");
}
