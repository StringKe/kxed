use super::*;
use crate::sdui::{RecordPage, TableGroup, TableQuery, TableSort};
use std::sync::Mutex;

pub(super) fn keys(page: &RecordPage) -> Vec<String> {
    page.records()
        .iter()
        .map(|row| row.key().to_string())
        .collect()
}

pub(super) async fn pagination(db: &DatabaseConnection) {
    let statements = Arc::new(Mutex::new(Vec::new()));
    let captured = statements.clone();
    let mut measured = db.clone();
    measured.set_metric_callback(move |info| {
        assert!(!info.failed);
        captured.lock().unwrap().push(info.statement.sql.clone());
    });
    let allowed = Arc::new(AtomicBool::new(true));
    let store = notes(measured, allowed.clone());
    let member = viewer("cursor");
    let mut ids = Vec::new();
    for (name, score, tag) in [
        ("A", 2, None),
        ("A", 2, Some("a")),
        ("A", 1, Some("a")),
        ("B", 3, None),
        ("B", 1, Some("z")),
    ] {
        ids.push(
            store
                .create(
                    &member,
                    &json!({"displayName":name,"score":score,"optionalTag":tag}),
                )
                .await
                .unwrap(),
        );
    }
    let foreign = store
        .create(
            &viewer("cursor-other"),
            &json!({"displayName":"A","score":2}),
        )
        .await
        .unwrap();
    for (query, order) in [
        (TableQuery::new(), vec![0, 1, 2, 3, 4]),
        (
            TableQuery::new()
                .with_group(TableGroup::ascending("displayName"))
                .with_sort(TableSort::descending("score")),
            vec![1, 0, 2, 3, 4],
        ),
        (
            TableQuery::new().with_sort(TableSort::ascending("optionalTag")),
            vec![0, 3, 1, 2, 4],
        ),
        (
            TableQuery::new().with_sort(TableSort::descending("optionalTag")),
            vec![4, 2, 1, 3, 0],
        ),
    ] {
        let mut query = query.cursor_pagination().with_per_page(2);
        let mut pages = Vec::new();
        loop {
            statements.lock().unwrap().clear();
            let page = store.list(&member, &query).await.unwrap();
            let executed = statements.lock().unwrap().clone();
            assert_eq!(executed.len(), 1, "{executed:?}");
            assert!(!executed[0].to_uppercase().contains("COUNT("));
            assert!(!executed[0].to_uppercase().contains("OFFSET"));
            assert_eq!(page.total(), None);
            let next = page.cursors().unwrap().next().map(str::to_string);
            pages.push(page);
            let Some(next) = next else { break };
            query.set_cursor(Some(next));
            assert!(pages.len() < 10);
        }
        let expected: Vec<_> = order
            .into_iter()
            .map(|index| ids[index].to_string())
            .collect();
        assert_eq!(pages.iter().flat_map(keys).collect::<Vec<_>>(), expected);
        for index in (1..pages.len()).rev() {
            query.set_cursor(
                pages[index]
                    .cursors()
                    .unwrap()
                    .previous()
                    .map(str::to_string),
            );
            assert_eq!(
                keys(&store.list(&member, &query).await.unwrap()),
                keys(&pages[index - 1])
            );
        }
        assert!(!pages[0].cursors().unwrap().has_previous());
    }
    let mut query = TableQuery::new().cursor_pagination().with_per_page(2);
    let first = store.list(&member, &query).await.unwrap();
    query.set_cursor(first.cursors().unwrap().next().map(str::to_string));
    store.delete(&member, ids[1].0).await.unwrap();
    let later = store
        .create(&member, &json!({"displayName":"Z","score":9}))
        .await
        .unwrap();
    let second = store.list(&member, &query).await.unwrap();
    assert_eq!(keys(&second), [ids[2].to_string(), ids[3].to_string()]);
    let private = store.list(&viewer("cursor-other"), &query).await.unwrap();
    assert_eq!(keys(&private), [foreign.to_string()]);
    let source = store.records(&member);
    allowed.store(false, Ordering::SeqCst);
    assert!(source.load(&query).await.is_err());
    allowed.store(true, Ordering::SeqCst);
    let token = query.cursor().unwrap().to_string();
    let mut malformed: serde_json::Value = serde_json::from_str(&token).unwrap();
    malformed["position"][0] = json!("invalid number");
    for cursor in ["{}".to_string(), "x".repeat(16_385), malformed.to_string()] {
        query.set_cursor(Some(cursor));
        statements.lock().unwrap().clear();
        let refused = ResourceError::from(store.list(&member, &query).await.unwrap_err());
        assert_eq!(refused.kind(), crate::fly::ResourceErrorKind::Invalid);
        assert!(!crate::sdui::RecordError::from(refused).is_forbidden());
        assert!(statements.lock().unwrap().is_empty());
    }
    query.set_search("Z");
    query.set_cursor(Some(token));
    assert!(store.list(&member, &query).await.is_err());
    query.set_search("");
    query.set_cursor(second.cursors().unwrap().next().map(str::to_string));
    store.delete(&member, ids[4].0).await.unwrap();
    store.delete(&member, later.0).await.unwrap();
    let empty = store.list(&member, &query).await.unwrap();
    assert!(empty.records().is_empty());
    query.set_cursor(empty.cursors().unwrap().previous().map(str::to_string));
    assert!(
        !store
            .list(&member, &query)
            .await
            .unwrap()
            .records()
            .is_empty()
    );
}

pub(super) async fn pages_past_the_total(db: &DatabaseConnection) {
    let statements = Arc::new(Mutex::new(Vec::new()));
    let captured = statements.clone();
    let mut measured = db.clone();
    measured.set_metric_callback(move |info| {
        captured.lock().unwrap().push(info.statement.sql.clone());
    });
    let store = notes(measured, Arc::new(AtomicBool::new(true)));
    let member = viewer("offset");
    for name in ["A", "B"] {
        store
            .create(&member, &json!({"displayName":name,"score":1}))
            .await
            .unwrap();
    }
    statements.lock().unwrap().clear();
    let beyond = TableQuery::new().with_per_page(1).with_page(u32::MAX);
    let page = store.list(&member, &beyond).await.unwrap();
    assert!(page.records().is_empty());
    assert_eq!(page.total(), Some(2));
    let executed = statements.lock().unwrap().clone();
    assert_eq!(executed.len(), 1, "only the count runs: {executed:?}");
    assert!(executed[0].to_uppercase().contains("COUNT("));
    let last = TableQuery::new().with_per_page(1).with_page(2);
    assert_eq!(store.list(&member, &last).await.unwrap().records().len(), 1);
}

pub(super) async fn composite_keys(db: &DatabaseConnection) {
    let store = SeaOrmStore::<entry::Entity>::new(
        db.clone(),
        [
            ColumnRule::new(entry::Column::Sequence)
                .writable()
                .create_only(),
            ColumnRule::new(entry::Column::Title).writable().sortable(),
        ],
        |viewer| async move {
            Ok(DataScope::tenant(
                entry::Column::TenantId,
                viewer.tenant().unwrap(),
            ))
        },
        |model| json!({"title":model.title}),
    )
    .unwrap();
    let member = viewer("cursor/composite");
    for sequence in [3, 1, 2] {
        store
            .create(&member, &json!({"sequence":sequence,"title":"same"}))
            .await
            .unwrap();
    }
    let mut query = TableQuery::new()
        .cursor_pagination()
        .with_per_page(1)
        .with_sort(TableSort::descending("title"));
    let mut sequences = Vec::new();
    loop {
        let page = store.list(&member, &query).await.unwrap();
        sequences.push(
            page.records()[0]
                .key()
                .parse::<RecordKey<(String, i32)>>()
                .unwrap()
                .0
                .1,
        );
        let Some(next) = page.cursors().unwrap().next() else {
            break;
        };
        query.set_cursor(Some(next.to_string()));
        assert!(sequences.len() < 4);
    }
    assert_eq!(sequences, [3, 2, 1]);
}
