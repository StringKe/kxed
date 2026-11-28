use super::super::time::{at, group_times, page_keys, walk, NEWEST, OLDEST, SEEDS, TIE};
use super::*;
use kxed_livecell_sdui::{TableGroup, TableQuery, TableSort};

pub(in super::super) async fn time_cursor(db: &DatabaseConnection) {
    let member = actor("7", "audit-time");
    let store = ledgers(db).with_audit(recorder()).unwrap();
    let mut ids = Vec::new();
    let mut times = Vec::new();
    for (title, stamp) in SEEDS {
        let id = store
            .create(&member, &json!({"title":title}))
            .await
            .unwrap()
            .0;
        let row = ledger::ActiveModel {
            id: Set(id),
            created_at: Set(at(stamp)),
            ..Default::default()
        }
        .update(db)
        .await
        .unwrap();
        ids.push(id.to_string());
        times.push(row.created_at);
    }
    let expected = |order: [usize; 4]| order.map(|index| ids[index].clone());
    let (store, member) = (&store, &member);
    let list = move |query: TableQuery| async move { store.list(member, &query).await.unwrap() };
    let sorted = walk(
        TableQuery::new()
            .with_sort(TableSort::descending("created_at"))
            .cursor_pagination()
            .with_per_page(1),
        list,
    )
    .await;
    assert_eq!(page_keys(&sorted), expected([2, 0, 3, 1]));
    let grouped = walk(
        TableQuery::new()
            .with_group(TableGroup::descending("created_at"))
            .with_sort(TableSort::ascending("title"))
            .cursor_pagination()
            .with_per_page(2),
        list,
    )
    .await;
    assert_eq!(page_keys(&grouped), expected([2, 3, 0, 1]));
    assert_eq!(
        grouped.iter().map(group_times).collect::<Vec<_>>(),
        [vec![times[2], times[3]], vec![times[0], times[1]]]
    );
}

pub(in super::super) async fn pivot_time_cursor(db: &DatabaseConnection) {
    let tenant = "audit-time-labels";
    let member = actor("3", tenant);
    let owners = ledgers(db).with_audit(recorder()).unwrap();
    let owner = owners
        .create(&member, &json!({"title":"Timeline"}))
        .await
        .unwrap()
        .0;
    let relation = labels(&owners);
    let mut ids = Vec::new();
    for ((name, pivot_stamp), label_stamp) in SEEDS.into_iter().zip([OLDEST, TIE, TIE, NEWEST]) {
        let id = relation
            .create(&member, owner, &json!({"name":name}), &json!({"rank":1}))
            .await
            .unwrap()
            .0;
        let (_, pivot) = relation.find(&member, owner, id).await.unwrap().unwrap();
        ledger_label::ActiveModel {
            id: Set(pivot.id),
            created_at: Set(at(pivot_stamp)),
            ..Default::default()
        }
        .update(db)
        .await
        .unwrap();
        label::ActiveModel {
            id: Set(id),
            created_at: Set(at(label_stamp)),
            ..Default::default()
        }
        .update(db)
        .await
        .unwrap();
        ids.push(id.to_string());
    }
    let (relation, member) = (&relation, &member);
    let list =
        move |query: TableQuery| async move { relation.list(member, owner, &query).await.unwrap() };
    for (sort, order) in [
        (TableSort::descending("pivot.created_at"), [2, 0, 3, 1]),
        (TableSort::descending("created_at"), [3, 1, 2, 0]),
    ] {
        let query = TableQuery::new()
            .with_sort(sort)
            .cursor_pagination()
            .with_per_page(1);
        let pages = walk(query, list).await;
        assert_eq!(page_keys(&pages), order.map(|index| ids[index].clone()));
    }
}
