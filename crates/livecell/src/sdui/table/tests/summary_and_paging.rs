//! 自定义合计行 `SummaryRow`、`PaginationMode::{Standard, Simple}` 与筛选徽标单元测试。

use crate::sdui::table::{
    ColumnAlign, FilterOption, FiltersLayout, MemoryRecords, PaginationMode, SelectFilter,
    SummaryCell, SummaryRow, Table, TableQuery, TableState, TextColumn,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

fn campaign_rows() -> Vec<Value> {
    vec![
        json!({"id": 1, "name": "C1", "cost": 100.0, "conversions": 10.0, "failed": 1.0, "total": 50.0}),
        json!({"id": 2, "name": "C2", "cost": 300.0, "conversions": 30.0, "failed": 4.0, "total": 50.0}),
        json!({"id": 3, "name": "C3", "cost": 200.0, "conversions": 10.0, "failed": 5.0, "total": 100.0}),
    ]
}

#[tokio::test]
async fn summary_row_supports_weighted_ratios_and_static_data_rows() {
    let source = MemoryRecords::new(campaign_rows()).summarize(|rows| {
        let sum = |key: &str| {
            rows.iter()
                .filter_map(|r| r.get(key).and_then(Value::as_f64))
                .sum::<f64>()
        };
        BTreeMap::from([
            ("cost".to_string(), json!(sum("cost"))),
            ("conversions".to_string(), json!(sum("conversions"))),
        ])
    });
    let mut state = TableState::new("ads", Arc::new(source));
    state.load().await;

    let weighted = SummaryRow::computed(|records, _page| {
        let cost: f64 = records
            .iter()
            .filter_map(|r| r.value().get("cost").and_then(Value::as_f64))
            .sum();
        let conv: f64 = records
            .iter()
            .filter_map(|r| r.value().get("conversions").and_then(Value::as_f64))
            .sum();
        let failed: f64 = records
            .iter()
            .filter_map(|r| r.value().get("failed").and_then(Value::as_f64))
            .sum();
        let total: f64 = records
            .iter()
            .filter_map(|r| r.value().get("total").and_then(Value::as_f64))
            .sum();
        let cpa = if conv > 0.0 { cost / conv } else { 0.0 };
        let fail_rate = if total > 0.0 {
            failed / total * 100.0
        } else {
            0.0
        };
        BTreeMap::from([
            (
                "cost".to_string(),
                SummaryCell::text(format!("${cpa:.2}"))
                    .label("CPA")
                    .align(ColumnAlign::End),
            ),
            (
                "conversions".to_string(),
                SummaryCell::text(format!("{fail_rate:.1}%")).label("Fail Rate"),
            ),
        ])
    })
    .label("Weighted");

    let static_row = SummaryRow::from_values([("name", "Target"), ("cost", "$10.00")]);

    let html = Table::make(&state)
        .column(TextColumn::make("name"))
        .column(TextColumn::make("cost").summarize().summary_label("Sum"))
        .column(TextColumn::make("conversions"))
        .summary_row(weighted)
        .summary_row(static_row)
        .render_to_string();

    assert!(html.contains("<tfoot>"), "{html}");
    assert!(html.contains("Sum") && html.contains("600"), "{html}");
    assert!(html.contains("data-summary-kind=\"custom\""), "{html}");
    assert!(html.contains("Weighted"), "{html}");
    assert!(html.contains("CPA") && html.contains("$12.00"), "{html}");
    assert!(
        html.contains("Fail Rate") && html.contains("5.0%"),
        "{html}"
    );
    assert!(html.contains("Target") && html.contains("$10.00"), "{html}");
}

#[tokio::test]
async fn simple_pagination_skips_total_and_renders_only_prev_next() {
    let mut state = TableState::new("events", Arc::new(MemoryRecords::new(campaign_rows())))
        .with_defaults(
            TableQuery::new()
                .with_per_page(2)
                .with_pagination_mode(PaginationMode::Simple),
        );
    state.read_location("/events", None);
    state.load().await;

    assert!(state.query().is_simple_pagination());
    assert_eq!(state.total_records(), None);
    assert_eq!(state.total_pages(), None);
    assert!(!state.has_previous_page());
    assert!(state.has_next_page());

    let html = crate::sdui::strip_kx_anchors(
        &Table::make(&state)
            .column(TextColumn::make("name"))
            .render_to_string(),
    );

    assert!(html.contains("data-pagination-mode=\"simple\""), "{html}");
    assert!(html.contains("events_page=2"), "{html}");
    // 不数总数，但写出本页范围，与游标分页一致。
    assert!(
        html.contains("<span class=\"kxed-pagination-total\">1-2</span>"),
        "{html}"
    );
    // 没有总数时仍标出当前页码，读者翻页后知道自己在第几页。
    assert!(
        html.contains("aria-current=\"page\" aria-label=\"Page 1\""),
        "{html}"
    );
    assert!(!html.contains("aria-label=\"Page 2\""), "{html}");
}

#[tokio::test]
async fn cursor_previous_returns_to_the_first_page_when_the_source_gives_no_previous_cursor() {
    use crate::sdui::{Record, RecordPage, record_loader};
    let source = record_loader(|_| async {
        Ok(RecordPage::new([Record::new("1", json!({"name": "a"}))])
            .with_cursors(None, Some("next".to_string())))
    });
    let mut state = TableState::new("rows", source)
        .with_defaults(TableQuery::new().with_per_page(1).cursor_pagination());
    state.read_location("/rows", None);
    state.load().await;
    assert!(!state.has_previous_page());

    state.read_location("/rows", Some("rows_cursor=next"));
    state.load().await;
    assert!(state.has_previous_page());
    assert_eq!(state.previous_url().as_deref(), Some("/rows"));
}

#[tokio::test]
async fn simple_pagination_auto_flips_back_when_last_page_is_emptied() {
    let mut state = TableState::new("events", Arc::new(MemoryRecords::new(campaign_rows())))
        .with_defaults(TableQuery::new().with_per_page(2).simple_pagination());
    state.read_location("/events", Some("events_page=2"));
    state.load().await;
    assert_eq!(state.query().page(), 2);
    assert_eq!(state.records().len(), 1);

    // 模拟删除末页唯一记录后仅剩 2 条数据，重新加载应自动回翻到第 1 页。
    let remaining: Vec<Value> = campaign_rows().into_iter().take(2).collect();
    state.set_source(Arc::new(MemoryRecords::new(remaining)));
    state.load().await;
    assert_eq!(state.query().page(), 1);
    assert_eq!(state.records().len(), 2);
}

#[tokio::test]
async fn zero_active_filters_never_renders_zero_badge() {
    let mut state = TableState::new("items", Arc::new(MemoryRecords::new(campaign_rows())));
    let build = |s: &TableState, layout: FiltersLayout| {
        Table::make(s)
            .column(TextColumn::make("name"))
            .filter(
                SelectFilter::make("name")
                    .label("Name")
                    .options([FilterOption::plain("C1")]),
            )
            .filters_layout(layout)
    };
    let caps = build(&state, FiltersLayout::Panel).capabilities();
    state = state.declare(caps);
    state.read_location("/items", None);
    state.load().await;

    let panel_empty = build(&state, FiltersLayout::Panel).render_to_string();
    assert!(
        !panel_empty.contains("kxed-table-filter-count"),
        "{panel_empty}"
    );

    let query_empty = build(&state, FiltersLayout::Query).render_to_string();
    assert!(
        !query_empty.contains("kxed-query-filter-count"),
        "{query_empty}"
    );

    state.read_location("/items", Some("items_f_name=C1"));
    state.load().await;
    let panel_active =
        super::support::strip_kx_anchors(&build(&state, FiltersLayout::Panel).render_to_string());
    assert!(
        panel_active.contains("<span class=\"kxed-table-filter-count\">1</span>"),
        "{panel_active}"
    );
}
