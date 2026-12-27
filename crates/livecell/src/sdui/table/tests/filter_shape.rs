//! `defaults` 里没有这一维时，筛选值从控件回传、写进地址、再从地址读回来，查出的行不变。

use super::support::{Render, update};
use crate::sdui::SchemaComponentExt;
use crate::sdui::table::{
    AdvancedSearch, CompositeFilter, FilterBar, FilterOption, MemoryRecords, RecordSource,
    SelectFilter, Table, TableQuery, TableState, TernaryFilter,
};
use serde_json::{Value, json};

fn source() -> MemoryRecords {
    MemoryRecords::new([
        json!({"id": 1, "cycle": "weekly", "enabled": true, "level": 1}),
        json!({"id": 2, "cycle": "monthly", "enabled": false, "level": 2.0}),
        json!({"id": 3, "cycle": "daily", "enabled": true, "level": 3}),
    ])
}

fn keys(state: &TableState) -> Vec<&str> {
    state.records().iter().map(|record| record.key()).collect()
}

/// 依次走控件回传与按地址重挂两条路，返回重挂后的表。
async fn both_ways(
    build: &dyn Fn(Table) -> Table,
    defaults: TableQuery,
    key: &str,
    value: Value,
    expected: &[&str],
) -> TableState {
    let fresh = || {
        let state = TableState::new("t", source()).with_defaults(defaults.clone());
        let capabilities = build(Table::make(&state)).capabilities();
        let mut state = state.declare(capabilities);
        state.read_location("/t", None);
        state
    };
    let mut live = fresh();
    live.handle_event(&update(&live.filter_target(key), value))
        .await;
    assert_eq!(keys(&live), expected, "控件回传 {key}");

    let url = live.url_for(live.query());
    let mut reopened = fresh();
    reopened.read_location("/t", url.split_once('?').map(|(_, query)| query));
    reopened.load().await;
    assert_eq!(keys(&reopened), expected, "从 {url} 重挂");
    assert_eq!(
        reopened.query().filter(key),
        live.query().filter(key),
        "{url}"
    );
    reopened
}

fn cycles() -> SelectFilter {
    SelectFilter::make("cycle").multiple().options([
        FilterOption::new("weekly", "每周"),
        FilterOption::new("monthly", "每月"),
        FilterOption::new("daily", "每日"),
    ])
}

#[tokio::test]
async fn a_multiple_select_keeps_every_choice_across_the_url() {
    let placements: [&dyn Fn(Table) -> Table; 5] = [
        &|table| table.filter(cycles()),
        &|table| table.filter(cycles().searchable()),
        &|table| table.filter_bar(FilterBar::new().advanced(cycles())),
        &|table| table.filter(CompositeFilter::make("by").option(cycles())),
        &|table| table.advanced_search(AdvancedSearch::new().filter(cycles())),
    ];
    // 默认值写成单值的多选同样按数组读回。
    let defaults = [
        TableQuery::new(),
        TableQuery::new().with_filter("cycle", json!("daily")),
    ];
    for build in placements {
        for defaults in &defaults {
            for (picked, expected) in [
                (json!(["weekly", "monthly"]), &["1", "2"][..]),
                (json!(["monthly"]), &["2"][..]),
            ] {
                both_ways(build, defaults.clone(), "cycle", picked, expected).await;
            }
        }
    }

    let state = both_ways(
        placements[0],
        TableQuery::new(),
        "cycle",
        json!(["weekly", "monthly"]),
        &["1", "2"],
    )
    .await;
    let html = placements[0](Table::make(&state)).render_schema_to_string(&Render::empty().ctx());
    assert!(html.contains("每周, 每月"), "触发器写出两项：{html}");
    assert!(!html.contains(IDLE), "有选中项时不是占位文字：{html}");

    let idle = TableState::new("t", source());
    let html = placements[0](Table::make(&idle)).render_schema_to_string(&Render::empty().ctx());
    assert!(html.contains(IDLE), "没选中时按占位文字上色：{html}");
}

/// 占位文字与单选下拉共用的类。
const IDLE: &str = "kxed-select-trigger-text kxed-tree-select-placeholder";

/// 控件与地址给的都是字符串，内存数据源按记录里的布尔与数字比对，与 `SeaOrmStore` 一致。
#[tokio::test]
async fn ternary_and_numeric_choices_match_typed_records() {
    let ternary: &dyn Fn(Table) -> Table = &|table| table.filter(TernaryFilter::make("enabled"));
    let level: &dyn Fn(Table) -> Table = &|table| {
        table.filter(SelectFilter::make("level").options(["1", "2"].map(FilterOption::plain)))
    };
    let levels: &dyn Fn(Table) -> Table = &|table| {
        table.filter(
            SelectFilter::make("level")
                .multiple()
                .options(["1", "2"].map(FilterOption::plain)),
        )
    };
    for (build, key, value, expected) in [
        (ternary, "enabled", json!("true"), &["1", "3"][..]),
        (ternary, "enabled", json!("false"), &["2"][..]),
        (level, "level", json!("2"), &["2"][..]),
        (levels, "level", json!(["1", "2"]), &["1", "2"][..]),
    ] {
        both_ways(build, TableQuery::new(), key, value, expected).await;
    }

    let excluded = source()
        .load(&TableQuery::new().with_filter("enabled_ne", json!("true")))
        .await
        .unwrap();
    assert_eq!(excluded.records().len(), 1);
    assert_eq!(excluded.records()[0].key(), "2");
}
