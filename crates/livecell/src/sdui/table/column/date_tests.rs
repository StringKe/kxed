//! 日期列合同：机器读值留在 `datetime`，人读文本可委托给闭包，按查看者时区显示时标记给 runtime 并保留 UTC 文本。

use super::DateColumn;
use super::tests::cell;
use crate::sdui::{ClosureCtx, DateEntry, Infolist};
use serde_json::json;

#[test]
fn date_cells_keep_the_machine_value_and_delegate_the_human_text() {
    let iso = cell(
        &DateColumn::make("created_at").date_only().utc(),
        json!({"created_at": "2026-09-05T11:22:33Z"}),
    );
    assert!(
        iso.contains("<time datetime=\"2026-09-05T11:22:33Z\">2026-09-05</time>"),
        "{iso}"
    );

    let default_tz = cell(
        &DateColumn::make("created_at"),
        json!({"created_at": "2026-09-05T11:22:33Z"}),
    );
    assert!(
        default_tz.contains("data-livecell-local-time=\"datetime\""),
        "{default_tz}"
    );

    let formatted = cell(
        &DateColumn::make("created_at").format_state_using(|_: &ClosureCtx| "五日前"),
        json!({"created_at": "2026-09-05T11:22:33Z"}),
    );
    assert!(formatted.contains(">五日前</time>"), "{formatted}");

    let missing = cell(
        &DateColumn::make("created_at").placeholder("--"),
        json!({"created_at": null}),
    );
    assert!(
        missing.contains("<span class=\"kxed-cell-empty\">--</span>"),
        "{missing}"
    );
    assert!(!missing.contains("<time"), "{missing}");
}

#[test]
fn empty_date_text_keeps_the_column_datetime_but_uses_the_entry_placeholder() {
    let record = json!({"created_at": "2026-09-05T11:22:33Z"});
    let machine = "2026-12-01T00:00:00Z";
    let column = cell(
        &DateColumn::make("created_at")
            .datetime(machine)
            .format_state_using("")
            .placeholder("missing")
            .prefix("[")
            .suffix("]"),
        record.clone(),
    );
    assert!(
        column.contains(&format!("[<time datetime=\"{machine}\"></time>]")),
        "{column}"
    );

    let details = Infolist::make(record)
        .entry(
            DateEntry::make("created_at")
                .datetime(machine)
                .format_state_using("")
                .placeholder("missing"),
        )
        .render_to_string();
    assert!(details.contains("missing"), "{details}");
    assert!(!details.contains("<time"), "{details}");
}

#[test]
fn viewer_time_zone_cells_mark_the_time_for_the_runtime_and_keep_the_utc_fallback() {
    let local = cell(
        &DateColumn::make("created_at")
            .viewer_time_zone()
            .prefix("at "),
        json!({"created_at": "2026-09-05T11:22:33Z"}),
    );
    assert!(
        local.contains("data-livecell-local-time=\"datetime\""),
        "{local}"
    );
    assert!(!local.contains("data-livecell-tz="), "{local}");
    assert!(
        local.contains("datetime=\"2026-09-05T11:22:33Z\""),
        "{local}"
    );
    assert!(
        local.contains("title=\"2026-09-05 11:22:33 UTC+00:00\""),
        "{local}"
    );
    assert!(local.contains(">2026-09-05 11:22:33</time>"), "{local}");
    assert!(local.contains("at <time"), "{local}");

    let date = cell(
        &DateColumn::make("created_at")
            .date_only()
            .viewer_time_zone(),
        json!({"created_at": "2026-09-05T23:22:33Z"}),
    );
    assert!(date.contains("data-livecell-local-time=\"date\""), "{date}");
    assert!(date.contains(">2026-09-05</time>"), "{date}");

    let custom = cell(
        &DateColumn::make("created_at")
            .viewer_time_zone()
            .format_state_using(|_: &ClosureCtx| "五日前"),
        json!({"created_at": "2026-09-05T11:22:33Z"}),
    );
    assert!(!custom.contains("data-livecell-local-time"), "{custom}");
}

#[cfg(feature = "fly")]
#[test]
fn explicit_utc_panel_does_not_follow_the_browser_time_zone() {
    use crate::fly::panel::{ViewerTimezone, timezone::scope_sync};

    let render = || {
        cell(
            &DateColumn::make("created_at")
                .date_only()
                .viewer_time_zone(),
            json!({"created_at": "2026-09-01T20:30:00Z"}),
        )
    };
    let html = scope_sync(&ViewerTimezone::utc(), render);
    assert!(html.contains("data-livecell-tz=\"UTC\""), "{html}");
    assert!(html.contains(">2026-09-01</time>"), "{html}");
    assert!(!render().contains("data-livecell-tz="));
}

#[test]
fn date_column_accepts_unix_seconds_and_millis_and_emits_utc_hover_and_relative() {
    // 2026-09-05T11:22:33Z == 1788607353s / 1788607353000ms
    let secs = cell(
        &DateColumn::make("created_at").viewer_time_zone(),
        json!({"created_at": 1_788_607_353_i64}),
    );
    assert!(secs.contains("datetime=\"2026-09-05T11:22:33Z\""), "{secs}");
    assert!(
        secs.contains("title=\"2026-09-05 11:22:33 UTC+00:00\""),
        "{secs}"
    );
    assert!(secs.contains(">2026-09-05 11:22:33</time>"), "{secs}");

    let millis = cell(
        &DateColumn::make("created_at").viewer_time_zone(),
        json!({"created_at": 1_788_607_353_456_i64}),
    );
    assert!(
        millis.contains("datetime=\"2026-09-05T11:22:33.456Z\""),
        "{millis}"
    );
    assert!(
        millis.contains("title=\"2026-09-05 11:22:33 UTC+00:00\""),
        "{millis}"
    );

    // 显式毫秒覆盖 1970-1973 早期小数值
    let early_ms = cell(
        &DateColumn::make("created_at").unix_ms(),
        json!({"created_at": 1_500_i64}),
    );
    assert!(
        early_ms.contains("datetime=\"1970-01-01T00:00:01.500Z\""),
        "{early_ms}"
    );

    // 1970 之前负秒数与相对时间模式
    let pre_epoch = cell(
        &DateColumn::make("created_at").unix_secs().relative(),
        json!({"created_at": -86_400_i64}),
    );
    assert!(
        pre_epoch.contains("datetime=\"1969-12-31T00:00:00Z\""),
        "{pre_epoch}"
    );
    assert!(
        pre_epoch.contains("data-livecell-local-time=\"relative\""),
        "{pre_epoch}"
    );
    assert!(
        pre_epoch.contains("title=\"1969-12-31 00:00:00 UTC+00:00\""),
        "{pre_epoch}"
    );

    // 纯 4 位年份字符串不被 Auto 误判为 1970 Unix 秒
    let year_str = cell(
        &DateColumn::make("created_at").utc(),
        json!({"created_at": "2026"}),
    );
    assert!(
        year_str.contains("<time datetime=\"2026\">2026</time>"),
        "{year_str}"
    );

    // 显式关闭 UTC tooltip 与越界整数安全降级
    let no_tip = cell(
        &DateColumn::make("created_at")
            .viewer_time_zone()
            .without_utc_tooltip(),
        json!({"created_at": 1_788_607_353_i64}),
    );
    assert!(!no_tip.contains("title="), "{no_tip}");

    let overflow = cell(
        &DateColumn::make("created_at").unix_secs(),
        json!({"created_at": i64::MAX}),
    );
    assert!(overflow.contains(&i64::MAX.to_string()), "{overflow}");
}

#[test]
fn calendar_date_never_emits_browser_timezone_rewrite_attributes() {
    let html = cell(
        &DateColumn::make("bill_date")
            .calendar_date()
            .viewer_time_zone(),
        json!({"bill_date": "2026-09-05"}),
    );
    assert!(html.contains("datetime=\"2026-09-05\""), "{html}");
    assert!(html.contains(">2026-09-05</time>"), "{html}");
    assert!(!html.contains("data-livecell-local-time"), "{html}");
    assert!(!html.contains("data-livecell-tz"), "{html}");
}

#[test]
fn date_column_unix_ms_sets_millisecond_temporal_kind_and_parses_string_millis() {
    use crate::sdui::table::column::TableColumn;
    use crate::sdui::{TemporalColumnKind, TimestampUnit};

    let col = DateColumn::make("event_at").unix_ms();
    assert_eq!(
        col.temporal_kind(),
        Some(TemporalColumnKind::Instant {
            date_only: false,
            unit: TimestampUnit::Milliseconds,
        })
    );

    let html = cell(&col, json!({"event_at": "1500"}));
    assert!(
        html.contains("datetime=\"1970-01-01T00:00:01.500Z\""),
        "{html}"
    );
}
