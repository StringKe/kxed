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
    for query in [
        TableQuery::new()
            .with_group(TableGroup::ascending("pivot.label"))
            .with_sort(TableSort::descending("pivot.rank")),
        TableQuery::new()
            .with_group(TableGroup::ascending("pivot.label"))
            .with_sort(TableSort::ascending("name")),
    ] {
        let mut query = query.cursor_pagination().with_per_page(2);
        let first = relation.list(&member, parent, &query).await.unwrap();
        assert_eq!(first.total(), None);
        assert_eq!(keys(&first), [ids[0].to_string(), ids[1].to_string()]);
        query.set_cursor(first.cursors().unwrap().next().map(str::to_string));
        let second = relation.list(&member, parent, &query).await.unwrap();
        assert_eq!(keys(&second), [ids[2].to_string(), ids[3].to_string()]);
        query.set_cursor(second.cursors().unwrap().next().map(str::to_string));
        let last = relation.list(&member, parent, &query).await.unwrap();
        assert_eq!(keys(&last), [ids[4].to_string()]);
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
}
