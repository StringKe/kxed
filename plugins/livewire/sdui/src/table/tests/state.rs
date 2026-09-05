use crate::table::query::{SortDirection, TableQuery};
use crate::table::records::{
    MemoryRecords, Record, RecordError, RecordFuture, RecordPage, RecordSource,
};
use crate::table::state::{LoadStatus, TableEvent, TableState, KEY_SELECTED};
use crate::{ComponentEvent, ComponentOperation};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

fn rows() -> Vec<Value> {
    (1..=7)
        .map(|id| json!({"id": id, "name": format!("row {id}"), "status": "open"}))
        .collect()
}

fn users() -> TableState {
    TableState::new("users", Arc::new(MemoryRecords::new(rows())))
        .with_defaults(TableQuery::new().with_per_page(2))
}

fn update(target: &str, value: Value) -> ComponentEvent {
    ComponentEvent {
        target: target.to_string(),
        payload: json!({"value": value.clone()}),
        operation: ComponentOperation::Update { value },
    }
}

fn call(target: &str) -> ComponentEvent {
    ComponentEvent {
        target: target.to_string(),
        payload: json!({}),
        operation: ComponentOperation::Call {
            params: Vec::new(),
            metadata: Value::Null,
        },
    }
}

/// 只成功一次的数据源：第二次开始失败，用来证明失败不会清空上一页。
struct FlakySource {
    served: AtomicBool,
}

impl RecordSource for FlakySource {
    fn load<'a>(&'a self, _query: &'a TableQuery) -> RecordFuture<'a> {
        let already_served = self.served.swap(true, Ordering::SeqCst);
        Box::pin(async move {
            if already_served {
                return Err(RecordError::new("upstream unavailable"));
            }
            Ok(RecordPage::new(vec![Record::new("1", json!({"id": 1}))]).with_total(1))
        })
    }
}

#[tokio::test]
async fn rebuilds_the_query_from_the_url_and_loads_that_page() {
    let mut table = users();
    table.from_location(
        "/users",
        Some("?users_page=3&users_sort=name&users_dir=desc"),
    );
    table.load().await;

    assert_eq!(table.query().page(), 3);
    assert_eq!(
        table.query().sort_direction("name"),
        Some(SortDirection::Descending)
    );
    assert_eq!(table.records().len(), 2);
    assert_eq!(table.records()[0].key(), "3");
    assert_eq!(table.total_pages(), Some(4));
    assert!(table.has_previous_page());
    assert!(table.has_next_page());
    assert_eq!(table.status(), &LoadStatus::Ready);
}

#[tokio::test]
async fn events_addressed_to_another_table_are_ignored() {
    let mut table = users();
    table.from_location("/users", None);
    table.load().await;

    for target in [
        "field:$table.orders.page",
        "field:$table.users_archive.page",
        "field:$table.users.unknown",
        "field:$table.users",
        "field:users.page",
        "$table.users.page",
    ] {
        let event = update(target, json!(4));
        assert_eq!(table.apply_event(&event), TableEvent::Ignored, "{target}");
        assert_eq!(table.query().page(), 1, "{target}");
    }
    let event = call("field:$table.users.page");
    assert_eq!(table.apply_event(&event), TableEvent::Ignored);
    assert_eq!(table.query().page(), 1);
}

#[tokio::test]
async fn table_events_move_the_query_and_reset_the_page() {
    let mut table = users();
    table.from_location("/users", None);
    let page = table.field_target("page");
    let sort = table.field_target("sort");

    assert_eq!(
        table.apply_event(&update(&page, json!("3"))),
        TableEvent::Reload
    );
    assert_eq!(table.query().page(), 3);
    assert_eq!(
        table.apply_event(&update(&page, json!(3))),
        TableEvent::Unchanged
    );

    assert_eq!(
        table.apply_event(&update(&sort, json!("name"))),
        TableEvent::Reload
    );
    assert_eq!(
        table.query().sort_direction("name"),
        Some(SortDirection::Ascending)
    );
    assert_eq!(table.query().page(), 1);

    table.apply_event(&update(&sort, json!("name")));
    assert_eq!(
        table.query().sort_direction("name"),
        Some(SortDirection::Descending)
    );
    table.apply_event(&update(&sort, json!("name")));
    assert_eq!(table.query().sort(), None);
}

#[tokio::test]
async fn filter_and_search_events_land_in_the_table_namespace() {
    let mut table = users();
    table.from_location("/users", None);
    let status = table.filter_target("status");
    let search = table.field_target("search");
    assert_eq!(table.field_target("page"), "field:$table.users.page");
    assert_eq!(status, "field:$table.users.f_status");

    let outcome = table.handle_event(&update(&status, json!("open"))).await;
    assert_eq!(outcome, TableEvent::Reload);
    assert_eq!(table.query().filter("status"), Some(&json!("open")));
    assert_eq!(table.snapshot().total(), Some(7));

    table.handle_event(&update(&status, json!(""))).await;
    assert_eq!(table.query().filter("status"), None);

    table.handle_event(&update(&search, json!("row 5"))).await;
    assert_eq!(table.query().search(), "row 5");
    assert_eq!(table.records().len(), 1);
    assert_eq!(table.records()[0].key(), "5");
}

#[tokio::test]
async fn selecting_rows_is_recognised_but_never_reloads() {
    let mut table = users();
    table.from_location("/users", None);
    let selected = table.field_target(KEY_SELECTED);
    assert_eq!(selected, "field:$table.users.selected");

    let query = table.query().clone();
    let outcome = table
        .handle_event(&update(&selected, json!(["1", "2"])))
        .await;
    assert_eq!(outcome, TableEvent::Unchanged);
    assert_eq!(table.query(), &query);
    assert_eq!(table.page_url(1), "/users");
}

#[tokio::test]
async fn a_failed_load_keeps_the_previous_page_and_records_the_error() {
    let source = Arc::new(FlakySource {
        served: AtomicBool::new(false),
    });
    let mut table = TableState::new("users", source);
    table.load().await;
    assert_eq!(table.records().len(), 1);
    assert_eq!(table.status(), &LoadStatus::Ready);

    table.load().await;
    assert_eq!(table.records().len(), 1);
    assert_eq!(table.records()[0].key(), "1");
    assert!(table.status().is_failed());
    assert_eq!(
        table.status().error().map(RecordError::message),
        Some("upstream unavailable")
    );
    assert!(table
        .status()
        .error()
        .is_some_and(RecordError::is_retryable));
}

#[tokio::test]
async fn page_and_sort_links_carry_the_whole_query() {
    let mut table = users();
    table.from_location("/users", Some("tab=members&users_page=2"));

    assert_eq!(table.page_url(3), "/users?tab=members&users_page=3");
    assert_eq!(
        table.sort_url("name"),
        "/users?tab=members&users_sort=name&users_dir=asc"
    );

    let mut revisited = users();
    revisited.from_location("/users", Some("users_per_page=2&users_page=3"));
    assert_eq!(revisited.query().page(), 3);
    assert_eq!(revisited.query().per_page(), 2);
    assert_eq!(revisited.page_url(1), "/users");
}
