use super::cursor::keys;
use super::*;
use crate::sdui::{RecordPage, TableGroup, TableQuery, TableSort};
use sea_orm::entity::prelude::DateTimeUtc;
use std::future::Future;

pub(super) const NEWEST: &str = "2026-01-03T08:00:00.500Z";
pub(super) const TIE: &str = "2026-01-02T08:00:00.123456Z";
pub(super) const OLDEST: &str = "2026-01-01T08:00:00.000001Z";
/// 插入顺序、标题顺序与时间顺序互不相同；两行同一时刻，边界值必须精确到微秒往返才能翻过去。
pub(super) const SEEDS: [(&str, &str); 4] = [
    ("Beta", TIE),
    ("Oldest", OLDEST),
    ("Newest", NEWEST),
    ("Alpha", TIE),
];

pub(super) fn at(stamp: &str) -> DateTimeUtc {
    use ::time::format_description::well_known::Rfc3339;
    DateTimeUtc::parse(stamp, &Rfc3339).unwrap()
}

pub(super) fn page_keys(pages: &[RecordPage]) -> Vec<String> {
    pages.iter().flat_map(keys).collect()
}

pub(super) fn group_times(page: &RecordPage) -> Vec<DateTimeUtc> {
    page.groups()
        .iter()
        .map(|group| at(group.label()))
        .collect()
}

/// `previous` 游标同样要解码边界值，所以翻到末页后还要逐页翻回并与去程对照。
pub(super) async fn walk<F, Fut>(mut query: TableQuery, list: F) -> Vec<RecordPage>
where
    F: Fn(TableQuery) -> Fut,
    Fut: Future<Output = RecordPage>,
{
    let mut pages = Vec::new();
    loop {
        let page = list(query.clone()).await;
        let next = page.cursors().unwrap().next().map(str::to_string);
        pages.push(page);
        let Some(next) = next else { break };
        query.set_cursor(Some(next));
        assert!(pages.len() < 10);
    }
    for index in (1..pages.len()).rev() {
        query.set_cursor(
            pages[index]
                .cursors()
                .unwrap()
                .previous()
                .map(str::to_string),
        );
        assert_eq!(keys(&list(query.clone()).await), keys(&pages[index - 1]));
    }
    assert!(!pages[0].cursors().unwrap().has_previous());
    pages
}

pub(super) async fn non_audited_columns(db: &DatabaseConnection) {
    let store = SeaOrmStore::<event::Entity>::new(
        db.clone(),
        [
            ColumnRule::new(event::Column::Title)
                .writable()
                .filterable(),
            ColumnRule::new(event::Column::StartsAt)
                .writable()
                .filterable()
                .sortable()
                .groupable(),
        ],
        |viewer| async move {
            Ok(DataScope::tenant(
                event::Column::TenantId,
                viewer.tenant().unwrap(),
            ))
        },
        |model: &event::Model| json!({"title":model.title}),
    )
    .unwrap();
    let member = viewer("time-columns");
    let mut ids = Vec::new();
    let mut times = Vec::new();
    for (title, stamp) in SEEDS {
        let id = store
            .create(&member, &json!({"title":title,"startsAt":stamp}))
            .await
            .unwrap();
        times.push(store.find(&member, id.0).await.unwrap().unwrap().starts_at);
        ids.push(id.to_string());
    }
    let expected = |order: Vec<usize>| -> Vec<String> {
        order.into_iter().map(|index| ids[index].clone()).collect()
    };
    for (name, value, order) in [
        ("title", json!("Alpha"), vec![3]),
        ("startsAt", json!(times[0]), vec![0, 3]),
    ] {
        let query = TableQuery::new().with_filter(name, value);
        let page = store.list(&member, &query).await.unwrap();
        assert_eq!(keys(&page), expected(order));
    }

    let (store, member) = (&store, &member);
    let list = move |query: TableQuery| async move { store.list(member, &query).await.unwrap() };
    let sorted = walk(
        TableQuery::new()
            .with_sort(TableSort::descending("startsAt"))
            .cursor_pagination()
            .with_per_page(1),
        list,
    )
    .await;
    assert_eq!(page_keys(&sorted), expected(vec![2, 0, 3, 1]));
    let grouped = walk(
        TableQuery::new()
            .with_group(TableGroup::ascending("startsAt"))
            .cursor_pagination()
            .with_per_page(2),
        list,
    )
    .await;
    assert_eq!(page_keys(&grouped), expected(vec![1, 0, 3, 2]));
    assert_eq!(
        grouped.iter().map(group_times).collect::<Vec<_>>(),
        [vec![times[1], times[0]], vec![times[3], times[2]]]
    );

    // DateRangeFilter 下推：2026-01-01T18:00:00Z 在上海属 01-02（02:00 CST），在纽约属 01-01（13:00 EST）
    let evening_id = store
        .create(
            member,
            &json!({"title": "Evening", "startsAt": "2026-01-01T18:00:00Z"}),
        )
        .await
        .unwrap()
        .to_string();
    let range_query = TableQuery::new()
        .with_filter("startsAt_from", json!("2026-01-02"))
        .with_filter("startsAt_to", json!("2026-01-02"));
    let sh = crate::fly::panel::ViewerTimezone::new("Asia/Shanghai").unwrap();
    let sh_page = crate::fly::panel::timezone::scope_async(sh, store.list(member, &range_query))
        .await
        .unwrap();
    let sh_keys = keys(&sh_page);
    assert!(sh_keys.contains(&evening_id), "{sh_keys:?}");
    assert!(sh_keys.contains(&ids[0]), "{sh_keys:?}");
    assert!(sh_keys.contains(&ids[3]), "{sh_keys:?}");
    assert!(!sh_keys.contains(&ids[1]), "{sh_keys:?}");
    assert!(!sh_keys.contains(&ids[2]), "{sh_keys:?}");

    let ny = crate::fly::panel::ViewerTimezone::new("America/New_York").unwrap();
    let ny_page = crate::fly::panel::timezone::scope_async(ny, store.list(member, &range_query))
        .await
        .unwrap();
    let ny_keys = keys(&ny_page);
    assert!(!ny_keys.contains(&evening_id), "{ny_keys:?}");
    assert!(ny_keys.contains(&ids[0]), "{ny_keys:?}");
    assert!(ny_keys.contains(&ids[3]), "{ny_keys:?}");
}
