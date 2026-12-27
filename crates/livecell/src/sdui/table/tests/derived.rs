//! 表单派生的字段名、记录投影与表格列：顶层字段按声明顺序，敏感字段与表单外的键都不出现。

use super::support::Render;
use crate::sdui::table::Table;
use crate::sdui::table::query::TableCapabilities;
use crate::sdui::table::records::MemoryRecords;
use crate::sdui::table::state::TableState;
use crate::sdui::{Grid, Repeater, Schema, SchemaComponentExt, Section, Tab, Tabs, TextInput};
use serde_json::json;
use std::sync::Arc;

fn form() -> Schema {
    Schema::new()
        .component(Section::make("Basics").schema([Grid::make(2u8).schema([
            TextInput::make("title").label("Headline"),
            TextInput::make("address.city"),
        ])]))
        .component(
            Tabs::make("more")
                .tabs([Tab::make("Extra").schema([TextInput::make("note").visible(false)])]),
        )
        .component(TextInput::make("password").sensitive())
        .component(Repeater::make("lines").schema([TextInput::make("qty")]))
}

#[test]
fn field_names_list_top_level_fields_in_declaration_order() {
    assert_eq!(
        form().field_names(),
        ["title", "address.city", "note", "lines"]
    );
}

#[test]
fn project_keeps_only_form_fields_of_a_record() {
    let record = json!({
        "id": 7,
        "title": "Ship",
        "address": {"city": "Oslo", "street": "Main"},
        "note": "n",
        "password": "hash",
        "tenant_id": "t1",
        "lines": [{"id": "l1", "qty": 2, "price": 9}],
    });
    assert_eq!(
        form().project(&record),
        json!({"title": "Ship", "address": {"city": "Oslo"}, "note": "n", "lines": [{"id": "l1", "qty": 2}]})
    );
    assert_eq!(
        form().project(&json!({"title": "Only"})),
        json!({"title": "Only"})
    );
}

#[tokio::test]
async fn a_schema_derived_table_has_one_text_column_per_field() {
    let rows = vec![
        json!({"id": 1, "title": "Ship", "address": {"city": "Oslo"}, "note": "n", "password": "hash", "lines": []}),
    ];
    let mut state = TableState::new("orders", Arc::new(MemoryRecords::new(rows)));
    state.load().await;
    let table = Table::from_schema(&state, form());

    assert_eq!(
        table.capabilities(),
        TableCapabilities::new().columns(["title", "address.city", "note", "lines"])
    );
    let html = table.render_schema_to_string(&Render::empty().ctx());
    assert!(html.contains(">Headline<"), "{html}");
    assert!(html.contains(">Oslo<"), "{html}");
    assert!(!html.contains("hash"), "{html}");
}
