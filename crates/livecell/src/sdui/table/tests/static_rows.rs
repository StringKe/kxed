use super::support::Render;
use crate::sdui::table::{Table, TextColumn};
use crate::sdui::SchemaComponentExt;
use serde_json::json;

#[test]
fn static_rows_render_a_read_only_table_without_state_or_events() {
    let context = Render::empty();
    let html = Table::static_rows("plans", [json!({"name": "Free"}), json!({"name": "Pro"})])
        .column(TextColumn::make("name").label("Plan"))
        .render_schema_to_string(&context.ctx());
    assert!(html.contains("Free") && html.contains("Pro"), "{html}");
    assert!(html.contains("Plan"), "{html}");
    assert!(!html.contains("aria-sort"), "{html}");
    assert!(!html.contains("kxed-pagination"), "{html}");
    assert!(!html.contains("data-livecell-event"), "{html}");
}
