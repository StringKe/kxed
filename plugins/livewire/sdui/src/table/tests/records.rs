use crate::table::query::{TableQuery, TableSort};
use crate::table::records::{
    record_loader, MemoryRecords, Record, RecordError, RecordPage, RecordSource,
};
use serde_json::{json, Value};
use std::sync::Arc;

fn rows() -> Vec<Value> {
    vec![
        json!({"id": 1, "name": "Ada", "status": "open", "team": {"name": "core"}}),
        json!({"id": 2, "name": "brian", "status": "closed", "team": {"name": "edge"}}),
        json!({"id": 3, "name": "Cleo", "status": "open", "team": {"name": "core"}}),
        json!({"id": 4, "name": "dave", "status": "open", "team": {"name": "edge"}}),
    ]
}

fn source() -> Arc<dyn RecordSource> {
    Arc::new(MemoryRecords::new(rows()).searchable(["name"]))
}

fn keys(page: &RecordPage) -> Vec<&str> {
    page.records().iter().map(Record::key).collect()
}

#[tokio::test]
async fn a_boxed_source_pages_records_from_the_query_offset() {
    let source = source();
    let page = source
        .load(&TableQuery::new().with_per_page(2).with_page(2))
        .await
        .expect("memory source always succeeds");
    assert_eq!(keys(&page), vec!["3", "4"]);
    assert_eq!(page.total(), Some(4));
    assert!(!page.has_more());
    assert_eq!(page.page_count(2), Some(2));
}

#[tokio::test]
async fn filters_and_search_shrink_the_total_before_paging() {
    let source = source();
    let filtered = source
        .load(&TableQuery::new().with_filter("status", json!("open")))
        .await
        .expect("memory source always succeeds");
    assert_eq!(keys(&filtered), vec!["1", "3", "4"]);
    assert_eq!(filtered.total(), Some(3));

    let searched = source
        .load(&TableQuery::new().with_search("CL"))
        .await
        .expect("memory source always succeeds");
    assert_eq!(keys(&searched), vec!["3"]);
}

#[tokio::test]
async fn sorting_is_case_insensitive_and_reaches_nested_paths() {
    let source = source();
    let ascending = source
        .load(&TableQuery::new().with_sort(TableSort::ascending("name")))
        .await
        .expect("memory source always succeeds");
    assert_eq!(keys(&ascending), vec!["1", "2", "3", "4"]);

    let descending = source
        .load(&TableQuery::new().with_sort(TableSort::descending("team.name")))
        .await
        .expect("memory source always succeeds");
    assert_eq!(keys(&descending), vec!["2", "4", "1", "3"]);
}

#[test]
fn a_page_without_a_total_reports_progress_with_has_more() {
    let page = RecordPage::new(vec![Record::new("a", json!({"id": "a"}))]).with_more(true);
    assert_eq!(page.len(), 1);
    assert!(!page.is_empty());
    assert_eq!(page.total(), None);
    assert_eq!(page.page_count(10), None);
    assert!(page.has_more());
}

#[tokio::test]
async fn a_closure_loader_receives_the_query_and_can_fail() {
    let source = record_loader(|query: TableQuery| async move {
        if query.offset() > 0 {
            return Err(RecordError::permanent("beyond the last page"));
        }
        Ok(RecordPage::new(vec![Record::keyed(
            json!({"id": 7, "page": query.page()}),
            "id",
            0,
        )])
        .with_total(1))
    });
    let first = source.load(&TableQuery::new()).await.expect("first page");
    assert_eq!(keys(&first), vec!["7"]);

    let error = source
        .load(&TableQuery::new().with_page(3))
        .await
        .expect_err("offsets beyond the data fail");
    assert_eq!(error.message(), "beyond the last page");
    assert!(!error.is_retryable());
}

#[test]
fn rows_without_the_key_field_fall_back_to_their_position() {
    let record = Record::keyed(json!({"name": "Ada"}), "id", 4);
    assert_eq!(record.key(), "4");
    assert_eq!(record.value(), &json!({"name": "Ada"}));
    assert_eq!(Record::keyed(json!({"id": 9}), "id", 0).key(), "9");
}
