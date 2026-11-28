use super::*;
use crate::fly::ResourceErrorKind;

async fn scores(
    store: &SeaOrmStore<note::Entity>,
    viewer: &Viewer,
    ids: &[i64],
) -> Vec<Option<i32>> {
    let mut found = Vec::new();
    for id in ids {
        let record = store.find(viewer, *id).await.unwrap();
        found.push(record.map(|record| record.score));
    }
    found
}

fn not_found(result: crate::fly::seaorm::StoreResult<()>) -> bool {
    matches!(result.map_err(ResourceError::from), Err(error) if error.kind() == ResourceErrorKind::NotFound)
}

/// 选中集合里混进别的租户的记录：逐条写入停在它那里、前面的保留，`transactional()` 整批回滚。
pub(super) async fn writes(db: &DatabaseConnection) {
    let store = notes(db.clone(), Arc::new(AtomicBool::new(true)));
    let (own, other) = (viewer("bulk-own"), viewer("bulk-other"));
    let mut ids = Vec::new();
    for name in ["First", "Second"] {
        let created = store
            .create(&own, &json!({"displayName": name, "score": 1}))
            .await
            .unwrap();
        ids.push(created.0);
    }
    let (first, second) = (ids[0], ids[1]);
    let foreign = store
        .create(&other, &json!({"displayName": "Foreign", "score": 1}))
        .await
        .unwrap()
        .0;

    let partial = store.bulk(&own, [first, foreign, second]);
    assert!(not_found(partial.update(&json!({"score": 50})).await));
    assert_eq!(scores(&store, &own, &ids).await, [Some(50), Some(1)]);

    let atomic = store.bulk(&own, [second, foreign]).transactional();
    assert!(not_found(atomic.update(&json!({"score": 70})).await));
    assert_eq!(scores(&store, &own, &ids).await, [Some(50), Some(1)]);

    let atomic = store.bulk(&own, [first, second]).transactional();
    atomic.update(&json!({"score": 80})).await.unwrap();
    assert_eq!(scores(&store, &own, &ids).await, [Some(80), Some(80)]);

    let atomic = store.bulk(&own, [first, foreign]).transactional();
    assert!(not_found(atomic.delete().await));
    assert_eq!(scores(&store, &own, &ids).await, [Some(80), Some(80)]);
    assert_eq!(scores(&store, &other, &[foreign]).await, [Some(1)]);

    store
        .bulk(&own, ids.clone())
        .transactional()
        .delete()
        .await
        .unwrap();
    assert_eq!(scores(&store, &own, &ids).await, [None, None]);
    store.bulk(&other, [foreign]).delete().await.unwrap();
}
