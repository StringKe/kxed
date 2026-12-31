use super::support::Render;
use crate::sdui::table::query::{TableGroup, TableQuery};
use crate::sdui::table::records::MemoryRecords;
use crate::sdui::table::state::TableState;
use crate::sdui::table::{
    FilterOption, MultiMoneyColumn, SelectFilter, Table, TernaryFilter, TextColumn,
};
use crate::sdui::{PreEscaped, SchemaComponentExt};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

fn rows() -> Vec<Value> {
    vec![
        json!({"id": 1, "name": "Ada", "team": "core", "cost": 10}),
        json!({"id": 2, "name": "Brian", "team": "core", "cost": 20}),
        json!({"id": 3, "name": "Cleo", "team": "edge", "cost": 30}),
    ]
}

fn source() -> Arc<MemoryRecords> {
    Arc::new(MemoryRecords::new(rows()).summarize(|rows| {
        let total: i64 = rows
            .iter()
            .filter_map(|row| row.get("cost").and_then(Value::as_i64))
            .sum();
        BTreeMap::from([("cost".to_string(), Value::from(total))])
    }))
}

async fn grouped() -> TableState {
    let mut state = TableState::new("users", source())
        .with_defaults(TableQuery::new().with_group(TableGroup::ascending("team")));
    state.read_location("/users", None);
    state.load().await;
    state
}

#[tokio::test]
async fn summaries_land_in_a_footer_row_and_after_every_group() {
    let state = grouped().await;
    let context = Render::empty();
    let html = super::support::strip_kx_anchors(
        &Table::make(&state)
            .column(TextColumn::make("name"))
            .column(TextColumn::make("cost").summarize().summary_label("Total"))
            .render_schema_to_string(&context.ctx()),
    );

    assert!(html.contains("<tfoot><tr class=\"kxed-table-summary\">"));
    assert!(html.contains("<td class=\"kxed-table-summary-cell\"><span class=\"kxed-table-description\">Total</span>60</td>"));
    assert!(html.contains(">30</td>"), "组汇总跟在各组末尾");
    assert_eq!(html.matches("kxed-table-summary\"").count(), 3);
}

#[tokio::test]
async fn stacked_tables_name_every_filled_summary_cell() {
    let state = grouped().await;
    let context = Render::empty();
    let html = super::support::strip_kx_anchors(
        &Table::make(&state)
            .stacked_on_narrow()
            .column(TextColumn::make("name").summarize_with("Total"))
            .column(TextColumn::make("team"))
            .column(TextColumn::make("cost").label("Cost").summarize())
            .render_schema_to_string(&context.ctx()),
    );

    assert!(
        html.contains(
            "<td class=\"kxed-table-summary-cell\" data-stack-title=\"\">Total</td><td class=\"kxed-table-summary-cell\"></td><td class=\"kxed-table-summary-cell\" data-label=\"Cost\">60</td>"
        ),
        "{html}"
    );
}

#[tokio::test]
async fn multi_currency_summary_wraps_each_currency_on_its_own() {
    let totals = |amounts: Value| {
        Arc::new(
            MemoryRecords::new(rows())
                .summarize(move |_| BTreeMap::from([("paid".to_string(), amounts.clone())])),
        )
    };
    let render = async |amounts: Value, custom: bool| {
        let mut state = TableState::new("users", totals(amounts));
        state.load().await;
        let paid = MultiMoneyColumn::make("paid").summarize();
        let paid = if custom {
            paid.summarize_with("-")
        } else {
            paid
        };
        let context = Render::empty();
        super::support::strip_kx_anchors(
            &Table::make(&state)
                .column(TextColumn::make("name"))
                .column(paid)
                .render_schema_to_string(&context.ctx()),
        )
    };

    let two = render(json!({"INR": 36000, "USD": 1500}), false).await;
    assert!(
        two.contains(
            "<span class=\"kxed-table-summary-part\">₹360.00</span><span class=\"kxed-table-summary-separator\"> / </span><span class=\"kxed-table-summary-part\">$15.00</span></td>"
        ),
        "{two}"
    );
    let one = render(json!({"INR": 36000}), false).await;
    assert!(one.contains(">₹360.00</td>"), "{one}");
    let custom = render(json!({"INR": 36000, "USD": 1500}), true).await;
    assert!(!custom.contains("kxed-table-summary-part"), "{custom}");
}

#[tokio::test]
async fn group_headers_span_the_table_and_carry_a_stable_key() {
    let state = grouped().await;
    let context = Render::empty();
    let html = super::support::strip_kx_anchors(
        &Table::make(&state)
            .column(TextColumn::make("name"))
            .column(TextColumn::make("team"))
            .render_schema_to_string(&context.ctx()),
    );

    assert!(html.contains(
        "<tr class=\"kxed-table-group-header\" data-livecell-key=\"group:core\"><th colspan=\"2\" scope=\"colgroup\"><span class=\"kxed-table-group-label\">core</span></th></tr>"
    ));
    assert!(html.contains("data-livecell-key=\"group:edge\""));
    let core = html.find("group:core").expect("first group renders");
    let ada = html.find("row:1").expect("first record renders");
    assert!(core < ada, "组标题排在组内第一行之前");
}

#[tokio::test]
async fn a_table_without_declared_summaries_renders_no_footer() {
    let state = grouped().await;
    let context = Render::empty();
    let html = Table::make(&state)
        .column(TextColumn::make("name"))
        .render_schema_to_string(&context.ctx());
    assert!(!html.contains("<tfoot>"));
    assert!(!html.contains("kxed-table-summary"));
}

#[tokio::test]
async fn filters_render_a_panel_and_a_clearable_indicator() {
    let table = |state: &TableState| {
        Table::make(state)
            .column(TextColumn::make("name"))
            .filter(SelectFilter::make("team").label("Team").options([
                FilterOption::new("core", "Core"),
                FilterOption::plain("edge"),
            ]))
            .filter(TernaryFilter::make("archived").label("Archived"))
            .filters_layout(crate::sdui::table::FiltersLayout::Panel)
    };
    let state = TableState::new("users", source());
    let capabilities = table(&state).capabilities();
    let mut state = state.declare(capabilities);
    state.read_location("/users", Some("users_f_team=core"));
    state.load().await;
    let context = Render::empty();
    let html =
        super::support::strip_kx_anchors(&table(&state).render_schema_to_string(&context.ctx()));

    assert!(!html.contains("<select"), "{html}");
    assert!(html.contains("class=\"kxed-table-filter-panel\""));
    assert!(
        html.contains("<summary class=\"kxed-button kxed-color-primary kxed-button-default\">"),
        "{html}"
    );
    assert!(html.contains("data-livecell-model=\"field:$table.users.f_team\""));
    assert!(html.contains("data-livecell-model=\"field:$table.users.f_archived\""));
    assert!(
        html.contains("aria-selected=\"true\" data-kxed-label=\"Core\" data-kxed-value=\"core\"")
    );
    assert!(html.contains("class=\"kxed-table-filter-indicator\""));
    assert!(html.contains("href=\"/users\">Team: Core</a>"));
    assert!(!html.contains("Archived:"), "未生效的筛选不出现在指示条上");
}

#[tokio::test]
async fn reordering_pairs_a_dragged_row_with_keyboard_steps() {
    let mut state = TableState::new("users", source());
    state.read_location("/users", None);
    state.load().await;
    let context = Render::empty();
    let html = super::support::strip_kx_anchors(
        &Table::make(&state)
            .reorderable()
            .column(TextColumn::make("name"))
            .render_schema_to_string(&context.ctx()),
    );

    assert!(html.contains("data-livecell-reorder=\"$table.users.$reorder\""));
    assert!(html.contains("data-livecell-click=\"$table.users.$reorder\""));
    assert!(html.contains("draggable=\"true\""));
    assert!(html.contains("data-livecell-reorder-index=\"0\""));
    assert!(html.contains("data-livecell-reorder-key=\"1\""));
    assert!(!html.contains("x-on:drag"), "{html}");
    crate::sdui::csp_subset::assert_csp_subset(&html);
    assert!(html.contains("data-livecell-params=\"[0,1,&quot;1&quot;]\""));
    assert!(html.contains("class=\"kxed-table-reorder-handle\""));
    assert!(
        html.contains("type=\"button\" aria-label=\"Move up: Ada\" disabled>Move up</button>"),
        "{html}"
    );
}

#[tokio::test]
async fn an_empty_table_can_carry_a_heading_description_and_action() {
    let mut state = TableState::new("users", Arc::new(MemoryRecords::new(Vec::new())));
    state.load().await;
    let context = Render::empty();
    let html = super::support::strip_kx_anchors(
        &Table::make(&state)
            .column(TextColumn::make("name"))
            .empty_heading("Nothing yet")
            .empty_description("Add the first record to get started")
            .empty_icon(PreEscaped("[]".to_string()))
            .render_schema_to_string(&context.ctx()),
    );

    assert!(html.contains("<td class=\"kxed-table-empty\" colspan=\"1\">"));
    assert!(html.contains("<p class=\"kxed-label\">Nothing yet</p>"));
    assert!(
        html.contains(
            "<p class=\"kxed-table-description\">Add the first record to get started</p>"
        )
    );
    assert!(html.contains("aria-hidden=\"true\""));
}

#[tokio::test]
async fn active_filters_or_search_override_custom_empty_heading_and_actions() {
    let caps = crate::sdui::TableCapabilities::new()
        .global_search()
        .filters(["status"]);
    for query in [
        None,
        Some("users_search=nonexistent"),
        Some("users_f_status=archived"),
        Some("users_search=x&users_f_status=inactive"),
    ] {
        let mut state = TableState::new("users", Arc::new(MemoryRecords::new(Vec::new())))
            .declare(caps.clone());
        state.read_location("/users", query);
        state.load().await;
        let html = Table::make(&state)
            .column(TextColumn::make("name"))
            .empty_heading("Nothing yet")
            .empty_description("Add the first record to get started")
            .empty_actions([crate::sdui::Link::make("New user", "/users/create")])
            .render_schema_to_string(&Render::empty().ctx());
        assert!(html.contains("data-state=\"empty\""), "{html}");
        for needle in ["No matching results", "Reset filters", "href=\"/users\""] {
            assert_eq!(html.contains(needle), query.is_some(), "{needle}: {html}");
        }
        if query.is_some() {
            assert!(html.contains("data-livecell-navigate"), "{html}");
        }
        for needle in [
            "Nothing yet",
            "Add the first record to get started",
            "/users/create",
        ] {
            assert_eq!(html.contains(needle), query.is_none(), "{needle}: {html}");
        }
    }
}
