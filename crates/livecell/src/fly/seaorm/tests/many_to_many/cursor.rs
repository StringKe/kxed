use super::super::cursor::keys;
use super::*;

pub(in crate::fly::seaorm::tests) async fn cursor_pagination(db: &DatabaseConnection) {
    let member = viewer("cursor-pivot");
    let parent = owner(db, &member, "Parent").await;
    let other = owner(db, &member, "Other").await;
    let allowed = admitted();
    let relation = relation(db, allowed.clone());
    let targets = tags(db);
    let mut ids = Vec::new();
    for (name, rank, label) in [
        ("A", 3, "one"),
        ("A", 3, "one"),
        ("B", 2, "one"),
        ("C", 4, "two"),
        ("D", 1, "two"),
    ] {
        let id = targets
            .create(&member, &json!({"name":name}))
            .await
            .unwrap();
        relation
            .attach(&member, parent, id.0, &json!({"rank":rank,"label":label}))
            .await
            .unwrap();
        ids.push(id);
    }
    let private = targets
        .create(&member, &json!({"name":"Private"}))
        .await
        .unwrap();
    relation
        .attach(&member, other, private.0, &json!({"rank":3,"label":"one"}))
        .await
        .unwrap();
    for (query, expected) in [
        (
            TableQuery::new()
                .with_group(TableGroup::ascending("pivot.label"))
                .with_sort(TableSort::descending("pivot.rank")),
            [1, 0, 2, 3, 4],
        ),
        (
            TableQuery::new()
                .with_group(TableGroup::ascending("pivot.label"))
                .with_sort(TableSort::ascending("name")),
            [0, 1, 2, 3, 4],
        ),
    ] {
        let mut query = query.cursor_pagination().with_per_page(2);
        let first = relation.list(&member, parent, &query).await.unwrap();
        assert_eq!(first.total(), None);
        assert_eq!(
            keys(&first),
            [ids[expected[0]].to_string(), ids[expected[1]].to_string()]
        );
        query.set_cursor(first.cursors().unwrap().next().map(str::to_string));
        let second = relation.list(&member, parent, &query).await.unwrap();
        assert_eq!(
            keys(&second),
            [ids[expected[2]].to_string(), ids[expected[3]].to_string()]
        );
        query.set_cursor(second.cursors().unwrap().next().map(str::to_string));
        let last = relation.list(&member, parent, &query).await.unwrap();
        assert_eq!(keys(&last), [ids[expected[4]].to_string()]);
        assert!(!last.cursors().unwrap().has_next());
        query.set_cursor(last.cursors().unwrap().previous().map(str::to_string));
        assert_eq!(
            keys(&relation.list(&member, parent, &query).await.unwrap()),
            keys(&second)
        );
        for scope in &allowed {
            scope.store(false, Ordering::SeqCst);
            assert!(relation.list(&member, parent, &query).await.is_err());
            scope.store(true, Ordering::SeqCst);
        }
        query.set_cursor(second.cursors().unwrap().previous().map(str::to_string));
        assert_eq!(
            keys(&relation.list(&member, parent, &query).await.unwrap()),
            keys(&first)
        );
    }
    let mut query = TableQuery::new().cursor_pagination().with_per_page(2);
    let first = relation.list(&member, parent, &query).await.unwrap();
    query.set_cursor(first.cursors().unwrap().next().map(str::to_string));
    relation.detach(&member, parent, ids[1].0).await.unwrap();
    assert_eq!(
        keys(&relation.list(&member, parent, &query).await.unwrap()),
        [ids[2].to_string(), ids[3].to_string()]
    );

    // 多对多跨表多列排序（pivot.label ASC, name DESC -> tiebreaker id DESC）+ Simple 分页跳过 COUNT(*)。
    let multi_query = TableQuery::new()
        .with_sorts([
            TableSort::ascending("pivot.label"),
            TableSort::descending("name"),
        ])
        .with_per_page(10);
    // 已 detach ids[1]：剩余 0("A","one"), 2("B","one"), 3("C","two"), 4("D","two")
    let expected = [
        ids[2].to_string(),
        ids[0].to_string(),
        ids[4].to_string(),
        ids[3].to_string(),
    ];
    let multi_page = relation.list(&member, parent, &multi_query).await.unwrap();
    assert_eq!(keys(&multi_page), expected);

    let mut multi_cursor = multi_query.cursor_pagination().with_per_page(2);
    let cp1 = relation.list(&member, parent, &multi_cursor).await.unwrap();
    assert_eq!(keys(&cp1), &expected[..2]);
    multi_cursor.set_cursor(cp1.cursors().unwrap().next().map(str::to_string));
    let cp2 = relation.list(&member, parent, &multi_cursor).await.unwrap();
    assert_eq!(keys(&cp2), &expected[2..]);
    assert!(!cp2.cursors().unwrap().has_next());

    let simple_query = TableQuery::new()
        .with_pagination_mode(crate::sdui::table::PaginationMode::Simple)
        .with_sorts([
            TableSort::ascending("pivot.label"),
            TableSort::descending("name"),
        ])
        .with_per_page(2)
        .with_page(1);
    let simple_page = relation.list(&member, parent, &simple_query).await.unwrap();
    assert_eq!(simple_page.total(), None);
    assert!(simple_page.has_more());
    assert_eq!(keys(&simple_page), &expected[..2]);
}
