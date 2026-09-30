use crate::table::query::{
    SortDirection, TableQuery, TableSort, DEFAULT_PER_PAGE, MAX_PER_PAGE, MAX_SEARCH_CHARS,
};
use serde_json::json;

#[test]
fn search_terms_are_cut_to_the_character_limit() {
    let long = "搜".repeat(MAX_SEARCH_CHARS + 50);
    let query = TableQuery::new()
        .with_search(long.clone())
        .with_column_search("email", long);
    assert_eq!(query.search().chars().count(), MAX_SEARCH_CHARS);
    assert_eq!(
        query
            .column_search("email")
            .map(|text| text.chars().count()),
        Some(MAX_SEARCH_CHARS)
    );
    assert_eq!(TableQuery::new().with_search("short").search(), "short");
}

#[test]
fn offset_counts_from_zero_while_pages_count_from_one() {
    let query = TableQuery::new().with_per_page(20);
    assert_eq!(query.page(), 1);
    assert_eq!(query.offset(), 0);
    assert_eq!(query.clone().with_page(2).offset(), 20);
    assert_eq!(query.clone().with_page(3).offset(), 40);
    assert_eq!(TableQuery::new().with_per_page(1).with_page(7).offset(), 6);
}

#[test]
fn sorting_a_column_cycles_ascending_descending_then_clear() {
    let mut query = TableQuery::new();
    query.toggle_sort("name");
    assert_eq!(query.sort(), Some(&TableSort::ascending("name")));
    assert_eq!(query.sort_direction("name"), Some(SortDirection::Ascending));
    query.toggle_sort("name");
    assert_eq!(query.sort(), Some(&TableSort::descending("name")));
    query.toggle_sort("name");
    assert_eq!(query.sort(), None);
    assert_eq!(query.sort_direction("name"), None);
}

#[test]
fn sorting_another_column_restarts_at_ascending() {
    let mut query = TableQuery::new();
    query.toggle_sort("name");
    query.toggle_sort("name");
    query.toggle_sort("email");
    assert_eq!(query.sort(), Some(&TableSort::ascending("email")));
}

#[test]
fn every_result_changing_update_resets_the_page() {
    let base = TableQuery::new().with_page(5);
    let mut query = base.clone();
    query.set_search("ada");
    assert_eq!(query.page(), 1);

    let mut query = base.clone();
    query.set_filter("status", json!("open"));
    assert_eq!(query.page(), 1);

    let mut query = base.clone();
    query.set_filter("status", json!("open"));
    query.set_page(5);
    query.clear_filter("status");
    assert_eq!(query.page(), 1);

    let mut query = base.clone();
    query.toggle_sort("name");
    assert_eq!(query.page(), 1);

    let mut query = base;
    query.set_per_page(10);
    assert_eq!(query.page(), 1);
}

#[test]
fn page_and_per_page_stay_inside_their_bounds() {
    let mut query = TableQuery::new();
    query.set_page(0);
    assert_eq!(query.page(), 1);
    assert_eq!(query.offset(), 0);
    query.set_per_page(0);
    assert_eq!(query.per_page(), 1);
    query.set_per_page(MAX_PER_PAGE + 500);
    assert_eq!(query.per_page(), MAX_PER_PAGE);
    assert_eq!(TableQuery::new().per_page(), DEFAULT_PER_PAGE);
}

#[test]
fn blank_filter_values_clear_the_filter() {
    let mut query = TableQuery::new().with_filter("status", json!("open"));
    query.set_filter("status", json!(""));
    assert_eq!(query.filter("status"), None);

    let mut query = TableQuery::new().with_filter("tags", json!(["a"]));
    query.set_filter("tags", json!([]));
    assert_eq!(query.filter("tags"), None);

    let mut query = TableQuery::new().with_filter("owner", json!("ada"));
    query.set_filter("owner", json!(null));
    assert!(query.filters().is_empty());
}

#[test]
fn directions_round_trip_through_their_wire_names() {
    assert_eq!(SortDirection::parse("asc"), Some(SortDirection::Ascending));
    assert_eq!(
        SortDirection::parse("DESC"),
        Some(SortDirection::Descending)
    );
    assert_eq!(SortDirection::parse("sideways"), None);
    assert_eq!(SortDirection::Ascending.as_str(), "asc");
    assert_eq!(
        SortDirection::Ascending.reversed(),
        SortDirection::Descending
    );
    assert_eq!(SortDirection::Descending.aria_sort(), "descending");
}
