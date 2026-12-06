//! `DateRangeFilter` 内置业务快捷预设、行内一键清除与展示时区半开区间 `[from, until+1d)` 测试。

use crate::sdui::table::{
    next_day_ymd, DateRangeFilter, DateRangePreset, MemoryRecords, Table, TableQuery, TableState,
    TextColumn,
};
use serde_json::json;
use std::sync::Arc;

#[test]
fn date_range_presets_resolve_correctly_across_month_and_leap_boundaries() {
    assert_eq!(
        DateRangePreset::Today.resolve_on(2024, 3, 1),
        ("2024-03-01".to_string(), "2024-03-01".to_string())
    );
    assert_eq!(
        DateRangePreset::Yesterday.resolve_on(2024, 3, 1),
        ("2024-02-29".to_string(), "2024-02-29".to_string())
    );
    assert_eq!(
        DateRangePreset::Last7Days.resolve_on(2024, 3, 1),
        ("2024-02-24".to_string(), "2024-03-01".to_string())
    );
    assert_eq!(
        DateRangePreset::Last30Days.resolve_on(2024, 3, 1),
        ("2024-02-01".to_string(), "2024-03-01".to_string())
    );
    assert_eq!(
        DateRangePreset::ThisMonth.resolve_on(2024, 3, 15),
        ("2024-03-01".to_string(), "2024-03-15".to_string())
    );
    assert_eq!(
        DateRangePreset::LastMonth.resolve_on(2024, 1, 10),
        ("2023-12-01".to_string(), "2023-12-31".to_string())
    );
    assert_eq!(
        DateRangePreset::LastMonth.resolve_on(2024, 3, 10),
        ("2024-02-01".to_string(), "2024-02-29".to_string())
    );
    assert_eq!(next_day_ymd("2024-02-28").as_deref(), Some("2024-02-29"));
    assert_eq!(next_day_ymd("2024-12-31").as_deref(), Some("2025-01-01"));
    assert_eq!(next_day_ymd("2024-02-30"), None);
}

#[test]
fn date_range_bounds_expose_half_open_interval_in_display_timezone() {
    let filter = DateRangeFilter::make("created").timezone_offset_minutes(8 * 60);
    let query = TableQuery::new()
        .with_filter("created_from", json!("2026-03-01"))
        .with_filter("created_to", json!("2026-03-07"));

    let bounds = filter.bounds(&query);
    assert_eq!(bounds.from.as_deref(), Some("2026-03-01"));
    assert_eq!(bounds.until.as_deref(), Some("2026-03-07"));
    assert_eq!(bounds.until_exclusive.as_deref(), Some("2026-03-08"));
    assert_eq!(
        bounds.from_rfc3339().as_deref(),
        Some("2026-03-01T00:00:00+08:00")
    );
    assert_eq!(
        bounds.until_exclusive_rfc3339().as_deref(),
        Some("2026-03-08T00:00:00+08:00")
    );
    assert_eq!(
        bounds.from_utc_rfc3339().as_deref(),
        Some("2026-02-28T16:00:00Z")
    );
    assert_eq!(
        bounds.until_exclusive_utc_rfc3339().as_deref(),
        Some("2026-03-07T16:00:00Z")
    );

    // IANA 时区精确处理 DST 春跳（纽约 2026-03-08：05:00Z -> 次日 04:00Z）与印度 +05:30
    let ny_filter = DateRangeFilter::make("created").time_zone("America/New_York");
    let ny_query = TableQuery::new()
        .with_filter("created_from", json!("2026-03-08"))
        .with_filter("created_to", json!("2026-03-08"));
    let ny_bounds = ny_filter.bounds(&ny_query);
    assert_eq!(
        ny_bounds.from_utc_rfc3339().as_deref(),
        Some("2026-03-08T05:00:00Z")
    );
    assert_eq!(
        ny_bounds.until_exclusive_utc_rfc3339().as_deref(),
        Some("2026-03-09T04:00:00Z")
    );

    let ist_filter = DateRangeFilter::make("created").time_zone("Asia/Kolkata");
    let ist_bounds = ist_filter.bounds(&ny_query);
    assert_eq!(
        ist_bounds.from_utc_rfc3339().as_deref(),
        Some("2026-03-07T18:30:00Z")
    );
    assert_eq!(
        ist_bounds.until_exclusive_utc_rfc3339().as_deref(),
        Some("2026-03-08T18:30:00Z")
    );
}

#[tokio::test]
async fn date_range_renders_builtin_presets_and_inline_clear_when_active() {
    let mut state = TableState::new(
        "logs",
        Arc::new(MemoryRecords::new([json!({"id": 1, "title": "A"})])),
    );
    let make_table = |s: &TableState| {
        Table::make(s).column(TextColumn::make("title")).filter(
            DateRangeFilter::make("created")
                .label("Created")
                .reference_date(2026, 4, 15),
        )
    };
    let caps = make_table(&state).capabilities();
    state = state.declare(caps);
    state.read_location("/logs", None);
    state.load().await;

    let idle_html = make_table(&state).render().__rendered().to_string();
    assert!(
        idle_html.contains("data-range-semantics=\"half-open\""),
        "{idle_html}"
    );
    assert!(idle_html.contains("data-preset=\"today\""), "{idle_html}");
    assert!(
        idle_html.contains("data-preset=\"yesterday\""),
        "{idle_html}"
    );
    assert!(
        idle_html.contains("data-preset=\"last_7_days\""),
        "{idle_html}"
    );
    assert!(
        idle_html.contains("data-preset=\"last_30_days\""),
        "{idle_html}"
    );
    assert!(
        idle_html.contains("data-preset=\"this_month\""),
        "{idle_html}"
    );
    assert!(
        idle_html.contains("data-preset=\"last_month\""),
        "{idle_html}"
    );
    assert!(
        idle_html.contains("logs_f_created_from=2026-04-09&amp;logs_f_created_to=2026-04-15"),
        "{idle_html}"
    );
    assert!(
        !idle_html.contains("kxed-date-range-clear"),
        "未选中日期时不应出现行内清除链接：{idle_html}"
    );

    // 激活「今日」预设后，应标记 active 并展示行内一键清除链接。
    state.read_location(
        "/logs",
        Some("logs_f_created_from=2026-04-15&logs_f_created_to=2026-04-15"),
    );
    state.load().await;
    let active_html = make_table(&state).render().__rendered().to_string();
    assert!(
        active_html.contains("kxed-date-range-clear"),
        "{active_html}"
    );
    assert!(
        active_html.contains("data-preset=\"today\"")
            && active_html.contains("data-kxed-active=\"true\""),
        "{active_html}"
    );
}
