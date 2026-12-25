use super::support::{Render, update};
use crate::sdui::SchemaComponentExt;
use crate::sdui::table::records::MemoryRecords;
use crate::sdui::table::state::TableState;
use crate::sdui::table::{FiltersLayout, Table, TextColumn};
use serde_json::{Value, json};
use std::sync::Arc;

fn build(state: &TableState) -> Table {
    Table::make(state)
        .searchable()
        .column(TextColumn::make("name").searchable())
        .filters_layout(FiltersLayout::Query)
}

/// 提交搜索后 store 里的草稿被写成 null，后退重挂回放它时，搜索框仍显示已生效的搜索词。
#[tokio::test]
async fn replaying_a_cleared_search_draft_keeps_the_applied_search_in_the_box() {
    let init = TableState::new(
        "users",
        Arc::new(MemoryRecords::new(vec![json!({"name": "Ada"})])),
    );
    let capabilities = build(&init).capabilities();
    let mut state = init.declare(capabilities);
    state.read_location("/users", None);
    state.apply_event(&update("field:$table.users.draft_search", json!("Ada")));
    state.submit_filters();
    state.load().await;

    state.apply_event(&update("field:$table.users.draft_search", Value::Null));
    assert_eq!(state.effective_search(), "Ada");
    let html = build(&state).render_schema_to_string(&Render::empty().ctx());
    assert!(html.contains("value=\"Ada\""), "{html}");

    state.apply_event(&update("field:$table.users.draft_search", json!("")));
    assert_eq!(state.effective_search(), "", "用户主动清空的草稿照常生效");
}
