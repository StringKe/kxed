//! 声明了默认值的筛选：取值等于默认值时不算用户加的条件，空态、标签、条数与清除入口只认与默认值不同的取值。

use super::support::{Render, strip_kx_anchors};
use crate::sdui::SchemaComponentExt;
use crate::sdui::table::{
    CompositeFilter, DateRangeFilter, FilterOption, FiltersLayout, MemoryRecords, SelectFilter,
    Table, TableQuery, TableState, TextColumn, TextFilter,
};
use serde_json::json;
use std::sync::Arc;

const LAYOUTS: [FiltersLayout; 4] = [
    FiltersLayout::Bar,
    FiltersLayout::Panel,
    FiltersLayout::Light,
    FiltersLayout::Query,
];

fn table(state: &TableState, layout: FiltersLayout) -> Table {
    Table::make(state)
        .column(TextColumn::make("name"))
        .searchable()
        .filter(SelectFilter::make("period").label("Period").options([
            FilterOption::new("d7", "Last 7 days"),
            FilterOption::new("d30", "Last 30 days"),
        ]))
        .filter(SelectFilter::make("team").label("Team").options([
            FilterOption::new("core", "Core"),
            FilterOption::new("edge", "Edge"),
        ]))
        .filters_layout(layout)
        .empty_heading("Nothing in this range")
        .empty_description("Pick a wider range")
}

async fn report(layout: FiltersLayout, query: Option<&str>) -> (TableState, String) {
    let state = TableState::new("report", Arc::new(MemoryRecords::new(Vec::new())))
        .with_defaults(TableQuery::new().with_filter("period", json!("d7")));
    let capabilities = table(&state, layout).capabilities();
    let mut state = state.declare(capabilities);
    state.read_location("/report", query);
    state.load().await;
    let html = table(&state, layout).render_schema_to_string(&Render::empty().ctx());
    (state, strip_kx_anchors(&html))
}

/// 表体空态之外的部分：标签、条数与清除入口。
fn above_rows(html: &str) -> &str {
    &html[..html.find("data-state=\"empty\"").expect("empty state")]
}

#[tokio::test]
async fn a_filter_at_its_default_is_not_an_active_condition() {
    for layout in LAYOUTS {
        // 默认值、写在地址里的默认值、清掉默认值：都没有用户加的条件。
        for query in [None, Some("report_f_period=d7"), Some("report_f_period=")] {
            let (state, html) = report(layout, query).await;
            assert!(!state.has_active_filters(), "{layout:?} {query:?}");
            assert!(html.contains("Nothing in this range"), "{html}");
            assert!(html.contains("Pick a wider range"), "{html}");
            for absent in [
                "No matching results",
                "Clear filters",
                "aria-label=\"Clear Period\"",
                "kxed-filter-chip",
                "kxed-table-filter-indicator",
                "filter-count",
            ] {
                assert!(!html.contains(absent), "{layout:?} {query:?} {absent}");
            }
        }
    }
}

#[tokio::test]
async fn clearing_returns_a_changed_filter_to_its_default() {
    for layout in LAYOUTS {
        let (state, html) = report(layout, Some("report_f_period=d30&report_f_team=core")).await;
        assert!(state.has_active_filters());
        assert!(html.contains("No matching results"), "{html}");
        assert!(!html.contains("Pick a wider range"), "{html}");
        assert_eq!(state.clear_all_filters_url(), "/report");
        assert_eq!(
            state.clear_filters_url(&["period"]),
            "/report?report_f_team=core"
        );
        assert_eq!(
            state.clear_filters_url(&["team"]),
            "/report?report_f_period=d30"
        );
        // 查询卡片的已生效条件在折叠项里才列出，这张表没有折叠项。
        if layout != FiltersLayout::Query {
            assert!(above_rows(&html).contains("Clear filters"), "{html}");
        }

        // 只改了团队：默认的时间段不跟着变成标签。
        let (_, html) = report(layout, Some("report_f_team=core")).await;
        if layout == FiltersLayout::Bar {
            assert_eq!(html.matches("class=\"kxed-filter-chip\"").count(), 1);
            assert!(html.contains("<span class=\"kxed-filter-chip-label\">Team</span>"));
        }
    }
}

#[tokio::test]
async fn the_light_layout_shows_a_default_value_without_marking_it_active() {
    let (_, html) = report(FiltersLayout::Light, None).await;
    assert!(
        html.contains("data-kxed-idle=\"true\">Last 7 days</span>"),
        "{html}"
    );
    assert!(!html.contains("data-kxed-active"), "{html}");

    let (_, html) = report(FiltersLayout::Light, Some("report_f_period=d30")).await;
    assert!(
        html.contains("<span class=\"kxed-light-filter-value\">Last 30 days</span>"),
        "{html}"
    );
    assert!(html.contains("aria-label=\"Clear Period\""), "{html}");
}

#[tokio::test]
async fn multi_key_filters_compare_and_clear_every_key() {
    let build = |state: &TableState| {
        Table::make(state)
            .column(TextColumn::make("name"))
            .filter(DateRangeFilter::make("day").label("Day"))
            .filter(
                CompositeFilter::make("by")
                    .option(TextFilter::make("code").label("Code"))
                    .option(TextFilter::make("phone").label("Phone")),
            )
    };
    for (query, chips) in [
        (None, 0),
        (Some("report_f_day_to=2026-12-20"), 1),
        (Some("report_f_code=B2"), 1),
        (Some("report_f_code=&report_f_phone=7"), 1),
        (Some("report_f_day_from=2026-11-01&report_f_code=B2"), 2),
    ] {
        let state = TableState::new("report", Arc::new(MemoryRecords::new(Vec::new())))
            .with_defaults(
                TableQuery::new()
                    .with_filter("day_from", json!("2026-12-01"))
                    .with_filter("day_to", json!("2026-12-31"))
                    .with_filter("code", json!("A1")),
            );
        let capabilities = build(&state).capabilities();
        let mut state = state.declare(capabilities);
        state.read_location("/report", query);
        state.load().await;
        let html = build(&state).render_schema_to_string(&Render::empty().ctx());
        assert_eq!(state.has_active_filters(), chips > 0, "{query:?}");
        assert_eq!(
            html.matches("class=\"kxed-filter-chip\"").count(),
            chips,
            "{query:?} {html}"
        );
        assert_eq!(
            state.clear_filters_url(&["day_from", "day_to", "code", "phone"]),
            "/report"
        );
    }
}
