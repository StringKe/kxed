use super::support::Render;
use crate::table::query::{SortDirection, TableCapabilities, TableGroup, TableQuery};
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
    let declared = TableCapabilities::new()
        .global_search()
        .sortable(["name"])
        .searchable(["name"])
        .filters(["status", "archived", "ids"])
        .groups(["status"]);
    TableState::new("users", Arc::new(MemoryRecords::new(rows())))
        .with_defaults(TableQuery::new().with_per_page(2))
        .declare(declared)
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

#[tokio::test]
async fn changing_the_query_invalidates_the_selection() {
    let mut table = users();
    table.from_location("/users", None);
    table.load().await;
    let before = Render::new(json!({"$table": {"users": {"selected": ["1", "2"]}}}));
    assert_eq!(table.selected(&before.ctx()), vec!["1", "2"]);

    let search = table.field_target("search");
    let outcome = table.handle_event(&update(&search, json!("row"))).await;
    assert_eq!(outcome, TableEvent::Reload);
    assert!(table.selection_is_stale());
    assert!(table.selected(&before.ctx()).is_empty());

    let selected = table.field_target(KEY_SELECTED);
    assert_eq!(
        table.apply_event(&update(&selected, json!(["2"]))),
        TableEvent::Unchanged
    );
    let after = Render::new(json!({"$table": {"users": {"selected": ["2"]}}}));
    assert!(!table.selection_is_stale());
    assert_eq!(table.selected(&after.ctx()), vec!["2"]);
}

#[tokio::test]
async fn a_table_can_keep_its_selection_across_queries() {
    let mut table = users().keep_selection_on_reload();
    table.from_location("/users", None);
    let render = Render::new(json!({"$table": {"users": {"selected": ["1"]}}}));
    let search = table.field_target("search");
    assert_eq!(
        table.handle_event(&update(&search, json!("row"))).await,
        TableEvent::Reload
    );
    assert!(!table.selection_is_stale());
    assert_eq!(table.selected(&render.ctx()), vec!["1"]);
}

#[tokio::test]
async fn toggling_a_column_is_applied_without_a_reload() {
    let mut table = users();
    table.from_location("/users", None);
    let columns = table.columns_target();
    assert_eq!(columns, "field:$table.users.cols");

    let outcome = table.apply_event(&update(&columns, json!(["name", "status"])));
    assert_eq!(outcome, TableEvent::Unchanged);
    assert!(outcome.is_applied());
    assert!(table.query().column_visible("name", true));
    assert!(!table.query().column_visible("email", false));
    assert!(!table.selection_is_stale());
    assert!(table.page_url(1).contains("users_cols=name%2Cstatus"));
}

#[tokio::test]
async fn grouping_and_column_search_move_the_query_and_reset_the_page() {
    let mut table = users();
    table.from_location("/users", Some("users_page=3"));
    let group = table.group_target();
    let direction = table.group_direction_target();
    let column_search = table.column_search_target("name");
    assert_eq!(column_search, "field:$table.users.s_name");

    assert_eq!(
        table.apply_event(&update(&group, json!("status"))),
        TableEvent::Reload
    );
    assert_eq!(
        table.query().group().map(TableGroup::column),
        Some("status")
    );
    assert_eq!(table.query().page(), 1);

    table.apply_event(&update(&direction, json!("desc")));
    assert_eq!(
        table.query().group().map(TableGroup::direction),
        Some(SortDirection::Descending)
    );

    table.apply_event(&update(&column_search, json!("row 5")));
    assert_eq!(table.query().column_search("name"), Some("row 5"));
    table.apply_event(&update(&group, json!("")));
    assert_eq!(table.query().group(), None);
}

#[tokio::test]
async fn wire_filter_values_take_the_shape_of_the_defaults() {
    let mut table = users().with_defaults(
        TableQuery::new()
            .with_filter("archived", json!(false))
            .with_filter("ids", json!([0])),
    );
    table.from_location("/users", None);
    let archived = table.filter_target("archived");
    let ids = table.filter_target("ids");

    table.apply_event(&update(&archived, json!("true")));
    assert_eq!(table.query().filter("archived"), Some(&json!(true)));

    table.apply_event(&update(&ids, json!(["3", "4"])));
    assert_eq!(table.query().filter("ids"), Some(&json!([3, 4])));

    table.apply_event(&update(&archived, json!("")));
    assert_eq!(table.query().filter("archived"), None);
}

#[tokio::test]
async fn changing_the_source_discards_records_totals_and_selection() {
    let mut table = users();
    table.load().await;
    assert_eq!(table.snapshot().total(), Some(7));
    table.set_source(Arc::new(MemoryRecords::new([json!({"id": 99})])));
    assert!(table.records().is_empty());
    assert_eq!(table.snapshot().total(), None);
    assert!(table.selection_is_stale());
    table.load().await;
    assert_eq!(table.records()[0].key(), "99");
    assert_eq!(table.snapshot().total(), Some(1));
}
