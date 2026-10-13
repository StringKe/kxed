use crate::{database, note};
use kxed_core::{Collection, Cursor, CursorQuery, PageLinks, PageMeta, PageQuery, StatusCode};
use kxed_plugin_seaorm::sea_orm::prelude::DateTimeUtc;
use kxed_plugin_seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter,
    QueryOrder,
};
use kxed_plugin_seaorm::PaginateJson;
use serde_json::json;

/// 秒以下的位数各不相同，三条一组还共用一个时刻：SQLite 按文本比较时间列，翻页要靠主键分出先后。
const INSTANTS: [&str; 4] = [
    "2026-10-13T08:00:00Z",
    "2026-10-13T08:00:00.5Z",
    "2026-10-13T08:00:00.123456Z",
    "2026-10-13T07:59:59.999999999Z",
];

async fn fill(db: &DatabaseConnection, rows: i64) {
    for id in 1..=rows {
        let instant = INSTANTS[usize::try_from(id / 3).unwrap() % INSTANTS.len()];
        let model = note::ActiveModel {
            id: Set(id),
            title: Set(if id % 2 == 0 { "even" } else { "odd" }.to_owned()),
            written_at: Set(instant.parse::<DateTimeUtc>().unwrap()),
        };
        model.insert(db).await.unwrap();
    }
}

fn page(uri: &str) -> PageQuery {
    PageQuery::from_uri(&uri.parse().unwrap()).unwrap()
}

fn cursor(uri: &str) -> CursorQuery {
    CursorQuery::from_uri(&uri.parse().unwrap()).unwrap()
}

fn ids(collection: &Collection<note::Model>) -> Vec<i64> {
    collection.data.iter().map(|row| row.id).collect()
}

#[tokio::test]
async fn a_page_carries_its_rows_the_total_and_links_that_keep_the_filter() {
    let db = database().await;
    fill(&db, 45).await;
    let select = || note::Entity::find().order_by_asc(note::Column::Id);

    let query = page("/notes?page=2&per_page=20&q=x");
    let second = select().paginate_json(&db, &query).await.unwrap();
    assert_eq!(ids(&second), (21..=40).collect::<Vec<_>>());
    let meta = PageMeta::Offset {
        page: 2,
        per_page: 20,
        total: 45,
        last_page: 3,
    };
    assert_eq!(second.meta, meta);
    let links = PageLinks {
        first: Some("/notes?per_page=20&q=x&page=1".to_owned()),
        last: Some("/notes?per_page=20&q=x&page=3".to_owned()),
        prev: Some("/notes?per_page=20&q=x&page=1".to_owned()),
        next: Some("/notes?per_page=20&q=x&page=3".to_owned()),
    };
    assert_eq!(second.links, links);

    // 总数跟随查询自己的条件。
    let even = select().filter(note::Column::Title.eq("even"));
    let filtered = even.paginate_json(&db, &page("/notes")).await.unwrap();
    assert_eq!(filtered.data.len(), 15);
    assert!(matches!(
        filtered.meta,
        PageMeta::Offset {
            total: 22,
            last_page: 2,
            ..
        }
    ));

    // 超过最后一页不是错误：没有数据，总数照给。
    let beyond = select().paginate_json(&db, &page("/notes?page=9")).await;
    let beyond = beyond.unwrap();
    assert!(beyond.data.is_empty());
    assert!(matches!(
        beyond.meta,
        PageMeta::Offset {
            total: 45,
            last_page: 3,
            ..
        }
    ));
}

/// 跟着 `links.next` 读到底，返回逐页拼起来的行与页数。
async fn read_all(db: &DatabaseConnection, first: &str, descending: bool) -> (Vec<i64>, usize) {
    let order = [note::Column::WrittenAt, note::Column::Id];
    let mut uri = first.to_owned();
    let (mut seen, mut pages) = (Vec::new(), 0);
    loop {
        let query = cursor(&uri);
        let select = note::Entity::find();
        let page = if descending {
            select.cursor_json_desc(db, &query, order).await.unwrap()
        } else {
            select.cursor_json(db, &query, order).await.unwrap()
        };
        pages += 1;
        seen.extend(ids(&page));
        let PageMeta::Cursor {
            has_more,
            next_cursor,
            ..
        } = &page.meta
        else {
            panic!("a cursor page has cursor meta: {:?}", page.meta);
        };
        assert_eq!(*has_more, next_cursor.is_some());
        assert_eq!(*has_more, page.links.next.is_some());
        match page.links.next {
            Some(next) => uri = next,
            None => return (seen, pages),
        }
    }
}

/// 逐页读到的行与数据库一次排好的顺序相同：不重、不漏，时间列的游标值经文本往返后仍落在原位。
#[tokio::test]
async fn cursor_pages_walk_every_row_once_in_both_directions() {
    let db = database().await;
    fill(&db, 23).await;
    let sorted = note::Entity::find()
        .order_by_asc(note::Column::WrittenAt)
        .order_by_asc(note::Column::Id)
        .all(&db)
        .await
        .unwrap();
    let ascending: Vec<i64> = sorted.iter().map(|row| row.id).collect();
    let descending: Vec<i64> = ascending.iter().rev().copied().collect();

    assert_eq!(read_all(&db, "/notes?limit=5", false).await, (ascending, 5));
    let newest_first = read_all(&db, "/notes?limit=5&tag=a", true).await;
    assert_eq!(newest_first, (descending, 5));

    // 恰好读完一页时没有下一页，不多给一个空页的游标。
    let exact = read_all(&db, "/notes?limit=23", false).await;
    assert_eq!(exact.1, 1);
}

#[tokio::test]
async fn a_cursor_that_does_not_fit_the_sort_columns_is_a_bad_request() {
    let db = database().await;
    fill(&db, 3).await;
    let by_id = [note::Column::Id];
    let by_time = [note::Column::WrittenAt, note::Column::Id];
    let cases = [
        (Cursor::new(vec![json!("abc")]), &by_id[..]),
        (Cursor::new(vec![json!(null)]), &by_id[..]),
        (Cursor::new(vec![json!(1), json!(2)]), &by_id[..]),
        (Cursor::new(vec![json!(1)]), &by_time[..]),
        (
            Cursor::new(vec![json!("yesterday"), json!(1)]),
            &by_time[..],
        ),
        (Cursor::new(vec![json!(1.5)]), &by_id[..]),
    ];
    for (after, order) in cases {
        let query = cursor(&format!("/notes?after={}", after.token()));
        let order = order.iter().copied();
        let refused = note::Entity::find().cursor_json(&db, &query, order).await;
        let error = refused.expect_err("the cursor does not match");
        assert_eq!(error.status(), StatusCode::BAD_REQUEST, "{after:?}");
        assert_eq!(error.code(), Some("invalid_page"), "{after:?}");
    }

    // 类型相符的游标照常生效，即使那一行并不存在。
    let query = cursor(&format!(
        "/notes?after={}",
        Cursor::new(vec![json!(1)]).token()
    ));
    let rest = note::Entity::find().cursor_json(&db, &query, by_id).await;
    assert_eq!(ids(&rest.unwrap()), [2, 3]);

    // 没有排序列是调用方的错误，不是客户端的。
    let first = cursor("/notes");
    let none = note::Entity::find().cursor_json(&db, &first, []).await;
    assert_eq!(
        none.unwrap_err().status(),
        StatusCode::INTERNAL_SERVER_ERROR
    );
}
