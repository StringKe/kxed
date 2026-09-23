use super::support::{update, Render};
use crate::{
    record_loader, Record, RecordError, RecordGroup, RecordPage, SchemaComponent, Table,
    TableState, TextColumn,
};
use serde_json::json;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

#[tokio::test]
async fn permanent_failure_discards_private_records_and_selection_until_reauthorized() {
    let revoked = Arc::new(AtomicBool::new(false));
    let permission = revoked.clone();
    let source = record_loader(move |_| {
        let permission = permission.clone();
        async move {
            if permission.load(Ordering::SeqCst) {
                return Err(RecordError::permanent("Membership revoked"));
            }
            Ok(
                RecordPage::new(vec![Record::new("42", json!({"name":"confidential row"}))])
                    .with_total(17)
                    .with_groups(vec![
                        RecordGroup::new("private", 0, 1).with_label("confidential group")
                    ]),
            )
        }
    });
    let mut state = TableState::new("members", source).keep_selection_on_reload();
    state.from_location("/members", None);
    let render = Render::new(json!({"$table":{"members":{"selected":["42"]}}}));
    state.load().await;
    assert_eq!(state.selected(&render.ctx()), vec!["42"]);
    assert_eq!(state.snapshot().total(), Some(17));
    assert!(html(&state, &render).contains("confidential row"));

    revoked.store(true, Ordering::SeqCst);
    state.load().await;
    assert!(state.records().is_empty());
    assert_eq!(state.snapshot().total(), None);
    assert!(state.snapshot().groups().is_empty());
    assert!(!state.has_next_page());
    assert!(state.selected(&render.ctx()).is_empty());
    assert!(state
        .status()
        .error()
        .is_some_and(|error| !error.is_retryable()));
    let denied = html(&state, &render);
    assert!(denied.contains("Membership revoked"));
    assert!(!denied.contains("confidential row"));
    assert!(!denied.contains("confidential group"));

    revoked.store(false, Ordering::SeqCst);
    state.load().await;
    assert!(html(&state, &render).contains("confidential row"));
    assert!(state.selected(&render.ctx()).is_empty());
    state.apply_event(&update(&state.field_target("selected"), json!(["42"])));
    assert_eq!(state.selected(&render.ctx()), vec!["42"]);
}

fn html(state: &TableState, render: &Render) -> String {
    Table::make(state)
        .column(TextColumn::make("name"))
        .render_schema(&render.ctx())
        .into_string()
}
