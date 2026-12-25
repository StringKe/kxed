//! 顶部 `FilterTabs`（`TableTab`）与多级表头 `ColumnGroup` 单元测试。

use crate::sdui::table::{
    ColumnAlign, ColumnGroup, FilterOption, FilterTabs, MemoryRecords, SelectFilter, SortDirection,
    Table, TableQuery, TableState, TableTab, TextColumn,
};
use serde_json::{Value, json};
use std::sync::Arc;

fn sample_rows() -> Vec<Value> {
    vec![
        json!({"id": 1, "name": "Alpha", "region": "us", "status": "pending", "cost": 100, "clicks": 10}),
        json!({"id": 2, "name": "Beta", "region": "eu", "status": "pending", "cost": 200, "clicks": 20}),
        json!({"id": 3, "name": "Gamma", "region": "us", "status": "approved", "cost": 300, "clicks": 30}),
    ]
}

fn tabs_def() -> FilterTabs {
    FilterTabs::make([
        TableTab::make("all", "All").badge_count(3),
        TableTab::make("pending", "Pending")
            .badge_count(2)
            .filter("status", json!("pending"))
            .columns(["name", "status"]),
        TableTab::make("approved", "Approved")
            .badge_count(1)
            .filter("status", json!("approved")),
    ])
}

#[tokio::test]
async fn filter_tabs_sync_url_preserve_filters_and_apply_extra_filters_and_columns() {
    let tabs = tabs_def();
    let mut state = TableState::new("orders", Arc::new(MemoryRecords::new(sample_rows())))
        .with_defaults(TableQuery::new().with_per_page(10));
    let caps = Table::make(&state)
        .column(TextColumn::make("name"))
        .column(TextColumn::make("region"))
        .column(TextColumn::make("status"))
        .filter(
            SelectFilter::make("region")
                .label("Region")
                .options([FilterOption::plain("us"), FilterOption::plain("eu")]),
        )
        .filter_tabs(tabs.clone())
        .capabilities();
    state = state.declare(caps);
    state.declare_tabs(&tabs);

    // 通过 ?tab=pending 与现有筛选器 orders_f_region=us 共同加载。
    state.read_location("/orders", Some("orders_f_region=us&tab=pending"));
    state.load().await;

    assert_eq!(state.query().tab(), Some("pending"));
    assert_eq!(state.query().filter("region"), Some(&json!("us")));
    assert_eq!(state.records().len(), 1);
    assert_eq!(state.records()[0].value()["name"], json!("Alpha"));

    let html = super::support::strip_kx_anchors(
        &Table::make(&state)
            .column(TextColumn::make("name"))
            .column(TextColumn::make("region"))
            .column(TextColumn::make("status"))
            .filter(SelectFilter::make("region").options([FilterOption::plain("us")]))
            .filter_tabs(tabs)
            .render_to_string(),
    );

    assert!(html.contains("class=\"kxed-table-tabs\""), "{html}");
    assert!(html.contains("role=\"tablist\""), "{html}");
    assert!(
        html.contains("data-tab=\"pending\"") && html.contains("aria-selected=\"true\""),
        "{html}"
    );
    assert!(
        html.contains("<span class=\"kxed-table-tab-badge\">2</span>"),
        "{html}"
    );
    // 切换其他标签的链接必须保留当前筛选器 orders_f_region=us。
    assert!(
        html.contains("orders_f_region=us&amp;orders_tab=approved"),
        "{html}"
    );
    // pending 标签声明了列集 ["name", "status"]，因此 region 列隐藏。
    assert!(
        html.contains(">Name<") && html.contains(">Status<"),
        "{html}"
    );
    let head = html
        .split("<thead")
        .nth(1)
        .and_then(|rest| rest.split("</thead>").next());
    assert!(!head.expect("thead").contains(">Region<"), "{html}");
    assert!(
        !html.contains("?tab=pending&amp;"),
        "切换链接不应残留旧的未前缀 tab 参数：{html}"
    );
}

#[tokio::test]
async fn filter_tabs_that_reset_filters_clear_them_on_switch_but_keep_sort_and_page_size() {
    let tabs = tabs_def().reset_filters_on_switch();
    let mut state = TableState::new("orders", Arc::new(MemoryRecords::new(sample_rows())))
        .with_defaults(TableQuery::new().with_per_page(10));
    let caps = Table::make(&state)
        .column(TextColumn::make("name").sortable())
        .column(TextColumn::make("status"))
        .filter(SelectFilter::make("region").options([FilterOption::plain("us")]))
        .filter_tabs(tabs.clone())
        .capabilities();
    state = state.declare(caps);
    state.declare_tabs(&tabs);
    let follow = |state: &mut TableState, url: String| {
        state.read_location("/orders", url.split_once('?').map(|(_, query)| query));
    };

    follow(
        &mut state,
        "/orders?orders_f_region=us&orders_sort=name&orders_per_page=20&orders_tab=pending".into(),
    );
    assert_eq!(state.query().filter("region"), Some(&json!("us")));
    let switched = state.tab_url("approved");
    let stay = state.tab_url("pending");

    follow(&mut state, stay);
    assert_eq!(
        state.query().filter("region"),
        Some(&json!("us")),
        "点当前标签不清空筛选"
    );

    follow(&mut state, switched);
    assert_eq!(state.query().tab(), Some("approved"));
    assert_eq!(state.query().filter("region"), None);
    assert_eq!(
        state.query().sort_direction("name"),
        Some(SortDirection::Ascending)
    );
    assert_eq!(state.query().per_page(), 20);
}

#[tokio::test]
async fn switching_a_resetting_tab_by_event_keeps_the_fixed_scope_from_defaults() {
    let tabs = tabs_def().reset_filters_on_switch();
    let mut state = TableState::new("orders", Arc::new(MemoryRecords::new(sample_rows())))
        .with_defaults(TableQuery::new().with_filter("region", json!("us")));
    let caps = Table::make(&state)
        .column(TextColumn::make("name"))
        .filter(SelectFilter::make("name").options([FilterOption::plain("Alpha")]))
        .filter_tabs(tabs.clone())
        .capabilities();
    state = state.declare(caps);
    state.declare_tabs(&tabs);
    state.read_location("/orders", Some("orders_f_name=Alpha&orders_tab=pending"));

    let event = crate::sdui::ComponentEvent {
        target: state.field_target("tab"),
        payload: json!({"value": "approved"}),
        operation: crate::sdui::ComponentOperation::Update {
            value: json!("approved"),
        },
    };
    state.apply_event(&event);
    state.load().await;

    assert_eq!(state.query().filter("name"), None);
    assert_eq!(state.query().filter("region"), Some(&json!("us")));
    let names: Vec<_> = state
        .records()
        .iter()
        .map(|r| r.value()["name"].clone())
        .collect();
    assert_eq!(names, vec![json!("Gamma")]);
}

#[tokio::test]
async fn column_group_renders_two_level_thead_with_fixed_and_sortable_columns() {
    let mut state = TableState::new("ads", Arc::new(MemoryRecords::new(sample_rows())));
    let build = |s: &TableState| {
        Table::make(s)
            .selectable()
            .column(
                TextColumn::make("name")
                    .label("Campaign")
                    .fixed_start()
                    .width("10rem")
                    .sortable(),
            )
            .column_group(
                ColumnGroup::make("Metrics")
                    .align(ColumnAlign::Center)
                    .column(TextColumn::make("cost").label("Cost").sortable())
                    .column(TextColumn::make("clicks").label("Clicks").sortable()),
            )
            .column(
                TextColumn::make("status")
                    .label("Status")
                    .fixed_end()
                    .width("8rem"),
            )
    };
    let caps = build(&state).capabilities();
    state = state.declare(caps);
    state.read_location("/ads", Some("ads_sort=cost&ads_dir=desc"));
    state.load().await;

    assert_eq!(
        state.query().sort_direction("cost"),
        Some(SortDirection::Descending)
    );
    let html = super::support::strip_kx_anchors(&build(&state).render_to_string());

    assert!(html.contains("data-header-level=\"group\""), "{html}");
    assert!(html.contains("data-header-level=\"leaf\""), "{html}");
    assert!(
        html.contains("colspan=\"2\"")
            && html.contains("scope=\"colgroup\"")
            && html.contains(">Metrics</th>"),
        "{html}"
    );
    // 前导选择列与未分组列（name、status）在第一行带 rowspan="2"。
    assert!(html.matches("rowspan=\"2\"").count() >= 3, "{html}");
    // 固定列与排序列在两级表头中均保留。
    assert!(html.contains("kxed-table-fixed-start"), "{html}");
    assert!(html.contains("kxed-table-fixed-end"), "{html}");
    assert!(html.contains("aria-sort=\"descending\""), "{html}");
}
