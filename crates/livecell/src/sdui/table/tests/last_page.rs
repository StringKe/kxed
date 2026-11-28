//! 页码越界：取回的总数说明当前页已不存在时，表格回到最后一页并让地址可以随后同步；游标模式不回退。

use crate::sdui::table::query::TableQuery;
use crate::sdui::table::records::{
    record_loader, MemoryRecords, Record, RecordPage, RecordSource, SharedRecordSource,
};
use crate::sdui::table::state::{LoadStatus, TableState};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

fn rows(count: u64) -> Vec<serde_json::Value> {
    (1..=count)
        .map(|id| json!({"id": id, "name": format!("row {id}")}))
        .collect()
}

/// 内存数据源外加取数计数，用来证明页码在范围内时只取一次。
fn counted(count: u64, loads: &Arc<AtomicUsize>) -> SharedRecordSource {
    let loads = loads.clone();
    record_loader(move |query: TableQuery| {
        loads.fetch_add(1, Ordering::SeqCst);
        let rows = MemoryRecords::new(rows(count));
        async move { rows.load(&query).await }
    })
}

fn users(source: SharedRecordSource) -> TableState {
    TableState::new("users", source).with_defaults(TableQuery::new().with_per_page(2))
}

fn keys(state: &TableState) -> Vec<&str> {
    state.records().iter().map(Record::key).collect()
}

#[tokio::test]
async fn a_page_past_the_last_one_loads_the_last_page_instead() {
    let loads = Arc::new(AtomicUsize::new(0));
    let mut table = users(counted(5, &loads));
    table.read_location("/users", Some("users_page=9"));
    table.load().await;
    assert_eq!(table.status(), &LoadStatus::Ready);
    assert_eq!(table.query().page(), 3);
    assert_eq!(keys(&table), ["5"]);
    assert_eq!(loads.load(Ordering::SeqCst), 2);
    assert!(!table.matches_location(), "the address still names page 9");
    assert_eq!(table.url_for(table.query()), "/users?users_page=3");
}

#[tokio::test]
async fn deleting_the_only_row_of_the_last_page_returns_to_the_page_before() {
    let loads = Arc::new(AtomicUsize::new(0));
    let mut table = users(counted(3, &loads));
    table.read_location("/users", Some("users_page=2"));
    table.load().await;
    assert_eq!(keys(&table), ["3"]);

    table.set_source(counted(2, &loads));
    table.load().await;
    assert_eq!(table.query().page(), 1);
    assert_eq!(keys(&table), ["1", "2"]);
    assert_eq!(table.url_for(table.query()), "/users");
}

#[tokio::test]
async fn an_empty_result_past_the_first_page_returns_to_page_one() {
    let loads = Arc::new(AtomicUsize::new(0));
    let mut table = users(counted(0, &loads));
    table.read_location("/users", Some("users_page=4"));
    table.load().await;
    assert_eq!(table.query().page(), 1);
    assert!(table.records().is_empty());
}

#[tokio::test]
async fn a_page_inside_the_total_is_loaded_once_and_kept() {
    let loads = Arc::new(AtomicUsize::new(0));
    let mut table = users(counted(5, &loads));
    table.read_location("/users", Some("users_page=2"));
    table.load().await;
    assert_eq!(table.query().page(), 2);
    assert_eq!(keys(&table), ["3", "4"]);
    assert_eq!(loads.load(Ordering::SeqCst), 1);
    assert!(table.matches_location());
}

/// 没有总数的数据源不知道最后一页在哪里，越界页照原样显示为空。
#[tokio::test]
async fn a_source_without_a_total_keeps_the_requested_page() {
    let source =
        record_loader(
            |_query: TableQuery| async move { Ok(RecordPage::new(Vec::<Record>::new())) },
        );
    let mut table = users(source);
    table.read_location("/users", Some("users_page=4"));
    table.load().await;
    assert_eq!(table.query().page(), 4);
    assert!(table.records().is_empty());
}

/// 游标模式没有页码可夹：地址里的游标取空了、数据源报了总数，也只取一次，游标与地址保持原样，不换成页码。
#[tokio::test]
async fn cursor_pagination_keeps_its_cursor_for_a_total() {
    let loads = Arc::new(AtomicUsize::new(0));
    let counter = loads.clone();
    let source = record_loader(move |_query: TableQuery| {
        counter.fetch_add(1, Ordering::SeqCst);
        async move {
            Ok(RecordPage::new(Vec::<Record>::new())
                .with_total(1)
                .with_cursors(Some("before".to_owned()), None))
        }
    });
    let defaults = TableQuery::new().with_per_page(2).cursor_pagination();
    let mut table = TableState::new("users", source).with_defaults(defaults);
    table.read_location("/users", Some("users_cursor=deep"));
    table.load().await;
    assert_eq!(table.status(), &LoadStatus::Ready);
    assert_eq!(loads.load(Ordering::SeqCst), 1);
    assert_eq!(table.query().cursor(), Some("deep"));
    assert!(table.matches_location());
}
