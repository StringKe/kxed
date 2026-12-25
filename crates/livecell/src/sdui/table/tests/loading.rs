use super::support::{Render, update};
use crate::sdui::table::records::MemoryRecords;
use crate::sdui::table::state::TableEvent;
use crate::sdui::{
    ComponentEvent, ComponentOperation, Record, RecordError, RecordGroup, RecordPage,
    SchemaComponentExt, Table, TableState, TextColumn, record_loader,
};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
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
                        RecordGroup::new("private", 0, 1).with_label("confidential group"),
                    ]),
            )
        }
    });
    let mut state = TableState::new("members", source).keep_selection_on_reload();
    state.read_location("/members", None);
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
    assert!(
        state
            .status()
            .error()
            .is_some_and(|error| !error.is_retryable())
    );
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

#[tokio::test]
async fn retryable_failure_offers_a_retry_that_reloads_the_same_query() {
    let failing = Arc::new(AtomicBool::new(true));
    let outage = failing.clone();
    let source = record_loader(move |_| {
        let outage = outage.clone();
        async move {
            if outage.load(Ordering::SeqCst) {
                return Err(RecordError::new("Orders are temporarily unavailable"));
            }
            Ok(RecordPage::new(vec![Record::new(
                "7",
                json!({"name":"order 7"}),
            )]))
        }
    });
    let mut state = TableState::new("orders", source);
    state.read_location("/orders", None);
    let render = Render::empty();
    state.load().await;
    let failed = html(&state, &render);
    assert!(failed.contains("Orders are temporarily unavailable"));
    let retry = format!(r#"data-livecell-click="{}""#, state.reload_action());
    assert!(failed.contains(&retry), "{failed}");

    failing.store(false, Ordering::SeqCst);
    let query = state.query().clone();
    let reload = call(&state.reload_action());
    assert_eq!(state.handle_event(&reload).await, TableEvent::Reload);
    assert_eq!(state.query(), &query);
    let ready = html(&state, &render);
    assert!(ready.contains("order 7"));
    assert!(!ready.contains(&retry));
}

#[tokio::test]
async fn permanent_failure_offers_no_retry() {
    let source =
        record_loader(|_| async { Err::<RecordPage, _>(RecordError::permanent("Cursor expired")) });
    let mut state = TableState::new("orders", source);
    state.read_location("/orders", None);
    state.load().await;
    let failed = html(&state, &Render::empty());
    assert!(failed.contains("Cursor expired"));
    assert!(!failed.contains(&state.reload_action()));
}

#[test]
fn reload_target_of_another_table_is_ignored() {
    let mut orders = TableState::new("orders", Arc::new(MemoryRecords::new([])));
    let archive = TableState::new("orders_archive", Arc::new(MemoryRecords::new([])));
    assert_eq!(
        orders.apply_event(&call(&archive.reload_action())),
        TableEvent::Ignored
    );
}

fn call(target: &str) -> ComponentEvent {
    ComponentEvent {
        target: target.to_string(),
        payload: json!({"params": []}),
        operation: ComponentOperation::Call {
            params: Vec::new(),
            metadata: Value::Null,
        },
    }
}

fn html(state: &TableState, render: &Render) -> String {
    Table::make(state)
        .column(TextColumn::make("name"))
        .render_schema_to_string(&render.ctx())
}
