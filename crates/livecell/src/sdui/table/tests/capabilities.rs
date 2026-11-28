use super::support::update;
use crate::sdui::store::{apply_field_operation, FieldApply};
use crate::sdui::table::query::{
    SortDirection, TableCapabilities, TableGroup, TableQuery, TableSort,
};
use crate::sdui::table::records::{record_loader, MemoryRecords, Record, RecordPage, RecordSource};
use crate::sdui::table::state::{TableEvent, TableState};
use crate::sdui::table::url::TableUrl;
use crate::sdui::table::{DateRangeFilter, SelectFilter, Table, TextColumn};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

/// `secret` 是记录里存在、但表格没有展示的字段。
fn rows() -> Vec<Value> {
    (1..=4)
        .map(|id| json!({"id": id, "name": format!("row {id}"), "status": "open", "secret": format!("s{id}")}))
        .collect()
}

fn declared() -> TableCapabilities {
    TableCapabilities::new()
        .sortable(["name"])
        .searchable(["name"])
        .filters(["status"])
        .groups(["status"])
}

fn keys(page: &RecordPage) -> Vec<&str> {
    page.records().iter().map(Record::key).collect()
}

/// 修复前 `TableUrl::decode` 照收任意列：隐藏的 `secret` 会成为排序、分组、筛选与搜索条件。
#[test]
fn the_url_drops_undeclared_keys_and_keeps_declared_ones() {
    let url = TableUrl::new("users").with_capabilities(declared());
    let defaults = TableQuery::new();
    let probe =
        "users_sort=secret&users_group=secret&users_f_secret=s1&users_s_secret=s&users_search=s1";
    assert_eq!(url.decode(probe, &defaults), defaults);

    let query = url.decode(
        "users_sort=name&users_dir=desc&users_group=status&users_f_status=closed&users_s_name=row",
        &defaults,
    );
    assert_eq!(query.sort(), Some(&TableSort::descending("name")));
    assert_eq!(query.group(), Some(&TableGroup::ascending("status")));
    assert_eq!(query.filter("status"), Some(&json!("closed")));
    assert_eq!(query.column_search("name"), Some("row"));
    assert_eq!(query.search(), "", "未声明全局搜索时搜索词不进入查询");
}

/// 默认排序列只能翻转方向，URL 不能借它换成另一个未声明的列。
#[test]
fn a_default_sort_column_can_flip_direction_but_not_widen() {
    let url = TableUrl::new("users");
    let defaults = TableQuery::new().with_sort(TableSort::descending("created_at"));
    let flipped = url.decode("users_sort=created_at&users_dir=asc", &defaults);
    assert_eq!(
        flipped.sort_direction("created_at"),
        Some(SortDirection::Ascending)
    );
    assert_eq!(url.decode("users_sort=secret", &defaults), defaults);
}

/// 修复前 wire 事件同样照收任意键，并以 Reload 触发取数与 `sync_url` 回显。
#[test]
fn wire_events_on_undeclared_keys_are_applied_without_changing_the_query() {
    let mut state =
        TableState::new("users", Arc::new(MemoryRecords::new(rows()))).declare(declared());
    state.read_location("/users", Some("tab=x&users_f_secret=s1&users_sort=secret"));
    assert_eq!(state.query(), &TableQuery::new());
    assert_eq!(state.page_url(2), "/users?tab=x&users_page=2");

    for (key, value) in [
        ("sort", json!("secret")),
        ("group", json!("secret")),
        ("search", json!("s1")),
        ("f_secret", json!("s1")),
        ("s_secret", json!("s")),
    ] {
        let event = update(&state.field_target(key), value);
        assert_eq!(state.apply_event(&event), TableEvent::Unchanged, "{key}");
    }
    assert_eq!(state.query(), &TableQuery::new());

    let sort = update(&state.field_target("sort"), json!("name"));
    assert_eq!(state.apply_event(&sort), TableEvent::Reload);
    assert_eq!(state.query().sort(), Some(&TableSort::ascending("name")));
}

/// 修复前 MemoryRecords 对任意路径执行：按 `secret` 筛选只剩一行，全局搜索比对全部顶层标量。
#[tokio::test]
async fn memory_records_only_filter_search_and_sort_declared_paths() {
    let source = MemoryRecords::new(rows());
    let probe = TableQuery::new()
        .with_filter("secret", json!("s2"))
        .with_column_search("secret", "s3")
        .with_sort(TableSort::descending("secret"))
        .with_capabilities(declared());
    assert_eq!(
        keys(&source.load(&probe).await.unwrap()),
        ["1", "2", "3", "4"]
    );

    let searched = TableQuery::new()
        .with_search("s2")
        .with_capabilities(declared());
    assert!(source.load(&searched).await.unwrap().is_empty());
    let named = TableQuery::new()
        .with_search("row 2")
        .with_capabilities(declared());
    assert_eq!(keys(&source.load(&named).await.unwrap()), ["2"]);

    let sorted = TableQuery::new()
        .with_sort(TableSort::descending("name"))
        .with_filter("status", json!("open"))
        .with_capabilities(declared());
    assert_eq!(
        keys(&source.load(&sorted).await.unwrap()),
        ["4", "3", "2", "1"]
    );
}

/// 数据源收到的查询带着声明，defaults 里的服务端维度一并算作已声明。
#[tokio::test]
async fn the_state_hands_its_declaration_to_the_source() {
    let seen: Arc<Mutex<Option<TableCapabilities>>> = Arc::new(Mutex::new(None));
    let recorder = seen.clone();
    let source = record_loader(move |query: TableQuery| {
        *recorder.lock().unwrap() = query.capabilities().cloned();
        async move { Ok(RecordPage::new(Vec::<Record>::new()).with_total(0)) }
    });
    let mut state = TableState::new("users", source)
        .with_defaults(TableQuery::new().with_group(TableGroup::ascending("team")))
        .declare(declared());
    state.load().await;
    let seen = seen
        .lock()
        .unwrap()
        .clone()
        .expect("query carries a declaration");
    assert!(seen.allows_sort("name") && seen.allows_filter("status"));
    assert!(seen.allows_group("team"));
    assert!(!seen.allows_sort("secret"));
}

#[test]
fn a_table_declares_what_its_columns_filters_and_toolbar_offer() {
    let state = TableState::new("users", Arc::new(MemoryRecords::new(rows())));
    let capabilities = Table::make(&state)
        .column(TextColumn::make("name").sortable().searchable())
        .column(
            TextColumn::make("team")
                .sortable_by("team.name")
                .searchable_by("team.code"),
        )
        .column(TextColumn::make("secret"))
        .filter(SelectFilter::make("status"))
        .filter(DateRangeFilter::make("created"))
        .group("status", "Status")
        .searchable()
        .capabilities();
    assert!(capabilities.allows_global_search());
    assert!(capabilities.allows_sort("name") && capabilities.allows_sort("team.name"));
    assert!(capabilities.allows_column_search("team.code"));
    assert!(capabilities.allows_filter("created_from") && capabilities.allows_filter("created_to"));
    assert!(capabilities.allows_group("status"));
    assert!(!capabilities.allows_sort("secret") && !capabilities.allows_filter("secret"));
    assert!(!capabilities.allows_sort("team") && !capabilities.allows_column_search("secret"));
}

/// 修复前 `$table.2024.sort` 让 store 把 `$table` 重建成数组，同页 `users` 表的选中集合被冲掉。
#[test]
fn a_numeric_table_name_keeps_the_table_namespace_an_object() {
    let mut state =
        TableState::new("2024", Arc::new(MemoryRecords::new(rows()))).declare(declared());
    assert_eq!(state.field_root(), "$table._2024");
    assert_eq!(state.field_target("page"), "field:$table._2024.page");

    let event = update(&state.field_target("sort"), json!("name"));
    let mut store = json!({"$table": {"users": {"selected": ["1"]}}});
    assert_eq!(
        apply_field_operation(&mut store, &event),
        FieldApply::Written
    );
    assert_eq!(store["$table"]["users"], json!({"selected": ["1"]}));
    assert_eq!(store["$table"]["_2024"]["sort"], json!("name"));
    assert_eq!(state.apply_event(&event), TableEvent::Reload);

    state.read_location("/reports", Some("2024_page=2"));
    assert_eq!(state.query().page(), 2);
    assert_eq!(state.page_url(3), "/reports?2024_page=3");
}
