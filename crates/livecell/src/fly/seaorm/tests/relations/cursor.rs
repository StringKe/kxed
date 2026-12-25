use super::super::cursor::keys;
use super::*;

pub(in crate::fly::seaorm::tests) async fn cursor_pagination(db: &DatabaseConnection) {
    let allowed = Arc::new(AtomicBool::new(true));
    let store = notes(db.clone(), allowed.clone());
    let child_allowed = Arc::new(AtomicBool::new(true));
    let relation = items(&store, child_allowed.clone());
    let member = viewer("cursor-relation");
    let parent = owner(&store, "cursor-relation", "Parent").await;
    let other = owner(&store, "cursor-relation", "Other").await;
    let mut ids = Vec::new();
    for title in ["One", "Two", "Three"] {
        ids.push(
            relation
                .create(&member, parent, &json!({"title":title}))
                .await
                .unwrap(),
        );
        relation
            .create(&member, other, &json!({"title":"Private"}))
            .await
            .unwrap();
    }
    let mut query = TableQuery::new().cursor_pagination().with_per_page(2);
    let first = relation.list(&member, parent, &query).await.unwrap();
    assert_eq!(keys(&first), [ids[0].to_string(), ids[1].to_string()]);
    query.set_cursor(first.cursors().unwrap().next().map(str::to_string));
    relation
        .dissociate(&member, parent, ids[1].0)
        .await
        .unwrap();
    let second = relation.list(&member, parent, &query).await.unwrap();
    assert_eq!(keys(&second), [ids[2].to_string()]);
    assert!(
        relation
            .list(&viewer("other-tenant"), parent, &query)
            .await
            .is_err()
    );
    allowed.store(false, Ordering::SeqCst);
    assert!(relation.list(&member, parent, &query).await.is_err());
    allowed.store(true, Ordering::SeqCst);
    child_allowed.store(false, Ordering::SeqCst);
    assert!(relation.list(&member, parent, &query).await.is_err());
    child_allowed.store(true, Ordering::SeqCst);
    query.set_cursor(second.cursors().unwrap().previous().map(str::to_string));
    assert_eq!(
        keys(&relation.list(&member, parent, &query).await.unwrap()),
        [ids[0].to_string()]
    );
}
