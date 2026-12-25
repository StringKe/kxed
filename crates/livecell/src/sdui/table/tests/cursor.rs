use super::support::{Render, update};
use crate::sdui::{
    MemoryRecords, RecordPage, RecordSource, SchemaComponentExt, SortDirection, Table, TableEvent,
    TableGroup, TableQuery, TableSort, TableState, TableUrl, TextColumn, record_loader,
};
use serde_json::json;
use std::sync::Arc;

fn query() -> TableQuery {
    TableQuery::new().with_per_page(2).cursor_pagination()
}
fn source(ids: &[u64]) -> MemoryRecords {
    MemoryRecords::new(
        ids.iter()
            .map(|id| json!({"id":id,"name":format!("row {id}")})),
    )
}
fn keys(page: &RecordPage) -> Vec<&str> {
    page.records().iter().map(|record| record.key()).collect()
}
fn next(query: &TableQuery, page: &RecordPage) -> TableQuery {
    let mut query = query.clone();
    query.set_cursor(Some(page.cursors().unwrap().next().unwrap().to_string()));
    query
}
fn previous(query: &TableQuery, page: &RecordPage) -> TableQuery {
    let mut query = query.clone();
    query.set_cursor(Some(
        page.cursors().unwrap().previous().unwrap().to_string(),
    ));
    query
}

#[tokio::test]
async fn cursors_move_both_ways_without_count_or_page_numbers() {
    let source = source(&[40, 10, 30, 20, 50]);
    let first = source.load(&query()).await.unwrap();
    assert_eq!(keys(&first), ["10", "20"]);
    assert_eq!(first.total(), None);
    assert!(first.has_more());
    assert_eq!(first.cursors().unwrap().previous(), None);
    let second_query = next(&query(), &first);
    let second = source.load(&second_query).await.unwrap();
    assert_eq!(keys(&second), ["30", "40"]);
    let back = source
        .load(&previous(&second_query, &second))
        .await
        .unwrap();
    assert_eq!(keys(&back), keys(&first));
    let last = source.load(&next(&second_query, &second)).await.unwrap();
    assert_eq!(keys(&last), ["50"]);
    assert_eq!(last.cursors().unwrap().next(), None);
    assert!(!last.has_more());
}

#[tokio::test]
async fn deleted_boundaries_and_inserts_do_not_shift_the_next_page() {
    let first = source(&[10, 20, 30, 40]).load(&query()).await.unwrap();
    let next_query = next(&query(), &first);
    let changed = source(&[0, 10, 15, 25, 30, 40]);
    let second = changed.load(&next_query).await.unwrap();
    assert_eq!(keys(&second), ["25", "30"]);
    let back = changed.load(&previous(&next_query, &second)).await.unwrap();
    assert_eq!(keys(&back), ["10", "15"]);

    let empty = source(&[10, 15]).load(&next_query).await.unwrap();
    assert!(empty.is_empty());
    assert_eq!(empty.cursors().unwrap().next(), None);
    let back = source(&[10, 15])
        .load(&previous(&next_query, &empty))
        .await
        .unwrap();
    assert_eq!(keys(&back), ["10", "15"]);
}

#[tokio::test]
async fn mixed_group_and_sort_order_uses_unique_keys_to_break_ties() {
    let source = MemoryRecords::new([
        json!({"id":5,"team":"beta","rank":2}),
        json!({"id":4,"team":"beta","rank":2}),
        json!({"id":3,"team":"alpha","rank":1}),
        json!({"id":2,"team":"alpha","rank":null}),
        json!({"id":1,"team":"alpha","rank":2}),
        json!({"id":6,"team":"hidden","rank":9}),
    ]);
    let mut query = query()
        .with_group(TableGroup::new("team", SortDirection::Ascending))
        .with_sort(TableSort::descending("rank"))
        .with_filter("team", json!(["alpha", "beta"]));
    let mut all = Vec::new();
    loop {
        let page = source.load(&query).await.unwrap();
        all.extend(keys(&page).into_iter().map(str::to_string));
        assert!(!page.groups().is_empty());
        if page.cursors().unwrap().next().is_none() {
            break;
        }
        query = next(&query, &page);
    }
    // rank 降序时，主键 tie-breaker 跟随降序（id 5 在 id 4 之前），与 SQL 同向索引扫描一致。
    assert_eq!(all, ["1", "3", "2", "5", "4"]);
}

#[test]
fn cursor_urls_round_trip_and_data_changes_discard_the_old_boundary() {
    let url = TableUrl::new("records");
    let mut current = query();
    current.set_cursor(Some("opaque&+/?%\"cursor".into()));
    let encoded = url.encode("other_page=4&panel=details", &current, &query());
    assert_eq!(url.decode(&encoded, &query()), current);
    assert!(encoded.contains("other_page=4&panel=details"));
    assert!(!encoded.contains("records_page="));
    // 游标首页与默认游标同为 None 时不写出多余的空 cursor 参数。
    assert_eq!(url.encode("", &query(), &query()), "");
    for change in [
        |query: &mut TableQuery| query.set_search("new"),
        |query: &mut TableQuery| query.set_sort(Some(TableSort::ascending("name"))),
        |query: &mut TableQuery| {
            query.set_group(Some(TableGroup::new("team", SortDirection::Ascending)))
        },
        |query: &mut TableQuery| query.set_column_search("name", "new"),
        |query: &mut TableQuery| query.set_filter("team", json!("alpha")),
        |query: &mut TableQuery| query.clear_filter("team"),
        |query: &mut TableQuery| query.clear_filters(),
        |query: &mut TableQuery| query.set_per_page(10),
    ] {
        let mut changed = current.clone();
        change(&mut changed);
        assert!(changed.uses_cursor());
        assert_eq!(changed.cursor(), None);
    }
    current.set_visible_columns(None);
    assert!(current.cursor().is_some());
}

/// 分页模式只由表的 defaults 决定。游标表声明游标就是为了避开总数统计与深 offset，URL 里塞一个页码不能把它切回页码模式；页码表同样不接游标。
#[test]
fn the_url_cannot_switch_a_table_into_the_other_pagination_mode() {
    let url = TableUrl::new("records");
    let forced = url.decode("records_page=40000000", &query());
    assert!(forced.uses_cursor());
    assert_eq!(forced.cursor(), None);
    assert_eq!(forced.offset(), 0);
    let both = url.decode("records_page=9&records_cursor=abc", &query());
    assert_eq!(both.cursor(), Some("abc"));

    let paged = url.decode("records_cursor=abc&records_page=3", &TableQuery::new());
    assert!(!paged.uses_cursor());
    assert_eq!(paged.page(), 3);
    assert!(
        !url.decode("records_cursor=abc", &TableQuery::new())
            .uses_cursor()
    );
}

#[tokio::test]
async fn cursor_table_links_restore_the_same_records_and_ignore_page_events() {
    let source = Arc::new(source(&[10, 20, 30, 40]));
    let mut state = TableState::new("rows", source.clone()).with_defaults(query());
    state.read_location("/records", None);
    state.load().await;
    let next = state.next_url().unwrap();
    assert!(next.contains("rows_cursor="));
    assert!(next.contains("rows_page=2"), "{next}");
    assert_eq!(state.previous_url(), None);
    assert_eq!(state.total_pages(), None);
    let render = |state: &TableState| {
        Table::make(state)
            .column(TextColumn::make("name"))
            .render_schema_to_string(&Render::empty().ctx())
    };
    let html = render(&state);
    assert!(html.contains("rel=\"next\""));
    assert!(html.contains(">1-2<"), "{html}");
    assert_eq!(html.matches("aria-current=\"page\"").count(), 1, "{html}");
    let mut restored = TableState::new("rows", source).with_defaults(query());
    restored.read_location("/records", next.split_once('?').map(|(_, query)| query));
    restored.load().await;
    assert_eq!(keys(restored.snapshot()), ["30", "40"]);
    assert_eq!(restored.query().cursor_page(), 2);
    assert_eq!(restored.query().offset(), 0);
    let html = render(&restored);
    assert!(html.contains(">3-4<"), "{html}");
    let current = &html[html.find("aria-current=\"page\"").expect("current page")..];
    assert!(
        current[..current.find("</a>").expect("link end")].contains(">2<"),
        "{current}"
    );
    let back = restored.previous_url().unwrap();
    assert!(!back.contains("rows_page="), "{back}");
    assert_eq!(
        restored.apply_event(&update(&restored.field_target("page"), json!(99))),
        TableEvent::Ignored
    );
    assert!(restored.previous_url().is_some());
    assert_eq!(restored.next_url(), None);
}

#[tokio::test]
async fn invalid_tokens_keys_and_incompatible_sources_fail_without_exposing_rows() {
    let first = source(&[10, 20, 30]).load(&query()).await.unwrap();
    let mut changed = next(&query(), &first);
    let token = changed.cursor().unwrap().to_string();
    changed.set_search("row");
    changed.set_cursor(Some(token));
    assert!(source(&[10, 20, 30]).load(&changed).await.is_err());
    for token in ["garbage".to_string(), "[0]".to_string(), "a".repeat(16_385)] {
        let mut invalid = query();
        invalid.set_cursor(Some(token));
        assert!(
            !source(&[10, 20])
                .load(&invalid)
                .await
                .unwrap_err()
                .is_retryable()
        );
    }
    for rows in [
        vec![json!({"name":"missing id"})],
        vec![json!({"id":1}), json!({"id":"1"})],
    ] {
        assert!(MemoryRecords::new(rows).load(&query()).await.is_err());
    }
    let source = record_loader(|_| async {
        Ok(RecordPage::new([crate::sdui::Record::new(
            "1",
            json!({"name":"unsupported"}),
        )]))
    });
    let mut state = TableState::new("rows", source).with_defaults(query());
    state.load().await;
    assert!(state.records().is_empty());
    assert!(
        state
            .status()
            .error()
            .is_some_and(|error| !error.is_retryable())
    );
}

#[tokio::test]
async fn cursor_errors_render_in_the_page_language() {
    let mut forged = query();
    forged.set_cursor(Some("garbage".to_string()));
    let error = source(&[10, 20]).load(&forged).await.unwrap_err();
    let zh = crate::sdui::Language::from(crate::sdui::Locale::parse("zh-CN").unwrap());
    assert_eq!(error.localized_message(&zh), "翻页链接已失效，请回到第一页");
    assert_eq!(
        error.message(),
        "The page link no longer applies; go back to the first page"
    );
    let duplicated = MemoryRecords::new([json!({"id":1}), json!({"id":"1"})]);
    let error = duplicated.load(&query()).await.unwrap_err();
    assert_eq!(
        error.localized_message(&zh),
        "列表无法翻页，请联系管理员处理"
    );
    assert!(!error.is_retryable());
}
