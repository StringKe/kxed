use super::support::{update, Render};
use crate::sdui::table::query::TableQuery;
use crate::sdui::table::records::MemoryRecords;
use crate::sdui::table::state::{TableEvent, TableState};
use crate::sdui::table::{
    CustomFilter, FiltersLayout, Table, TextColumn, FILTER_RESET, FILTER_SUBMIT,
};
use crate::sdui::{ComponentEvent, ComponentOperation, Schema, SchemaComponent, TextInput};
use serde_json::{json, Value};
use std::sync::Arc;

fn table(state: &TableState, layout: FiltersLayout) -> Table {
    Table::make(state)
        .column(TextColumn::make("name"))
        .filter(CustomFilter::bound("Name", ["name"], |filter| {
            Schema::new().component(TextInput::make(filter.field_name("name")).label("Name"))
        }))
        .filters_layout(layout)
}

async fn users(layout: FiltersLayout) -> TableState {
    let rows = vec![
        json!({"id": 1, "name": "Ada"}),
        json!({"id": 2, "name": "Brian"}),
    ];
    let state = TableState::new("users", Arc::new(MemoryRecords::new(rows)))
        .with_defaults(TableQuery::new());
    let capabilities = table(&state, layout).capabilities();
    let mut state = state.declare(capabilities);
    state.read_location("/users", None);
    state.load().await;
    state
}

fn html(state: &TableState, layout: FiltersLayout) -> String {
    table(state, layout)
        .render_schema(&Render::empty().ctx())
        .into_string()
}

fn call(param: &str) -> ComponentEvent {
    ComponentEvent {
        target: "$table.users.$filters".to_string(),
        payload: json!({"params": [param]}),
        operation: ComponentOperation::Call {
            params: vec![json!(param)],
            metadata: Value::Null,
        },
    }
}

#[tokio::test]
async fn a_bound_custom_filter_writes_drafts_in_query_and_light_layouts_only() {
    for layout in [FiltersLayout::Query, FiltersLayout::Light] {
        let state = users(layout).await;
        let html = html(&state, layout);
        assert!(
            html.contains("data-livecell-field=\"$table.users.draft_name\""),
            "{html}"
        );
        assert!(!html.contains("field:$table.users.f_name"), "{html}");
    }
    let state = users(FiltersLayout::Panel).await;
    let panel = html(&state, FiltersLayout::Panel);
    assert!(
        panel.contains("data-livecell-field=\"$table.users.f_name\""),
        "{panel}"
    );
    assert!(!panel.contains("draft_name"), "{panel}");
}

#[tokio::test]
async fn custom_filter_drafts_apply_on_submit_and_are_dropped_on_reset() {
    let mut state = users(FiltersLayout::Query).await;
    let draft = update("field:$table.users.draft_name", json!("Ada"));
    assert_eq!(state.apply_event(&draft), TableEvent::Unchanged);
    assert_eq!(state.query().filter("name"), None, "草稿不改查询");
    assert_eq!(state.filter_draft("name"), Some(&json!("Ada")));

    assert_eq!(
        state.handle_event(&call(FILTER_SUBMIT)).await,
        TableEvent::Reload
    );
    assert_eq!(state.query().filter("name"), Some(&json!("Ada")));
    assert!(!state.has_drafts());

    let draft = update("field:$table.users.draft_name", json!("Brian"));
    assert_eq!(state.apply_event(&draft), TableEvent::Unchanged);
    assert_eq!(state.apply_event(&call(FILTER_RESET)), TableEvent::Reload);
    assert_eq!(state.filter_draft("name"), None);
    assert_eq!(state.query().filter("name"), None);
    assert_eq!(state.url_for(state.query()), "/users");
}
