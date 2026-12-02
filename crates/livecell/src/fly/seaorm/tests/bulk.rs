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

    // 旧 update API 保持原始 StoreError 形态，update_with_report 显式附带 BulkReport。
    let partial = store.bulk(&own, [first, foreign, second]);
    let partial_err = partial
        .update_with_report(&json!({"score": 50}))
        .await
        .unwrap_err();
    assert_eq!(partial_err.kind(), ResourceErrorKind::NotFound);
    assert_eq!(
        partial_err.bulk_report(),
        Some(&crate::fly::BulkReport::stopped_at(
            1,
            foreign.to_string(),
            1
        ))
    );
    assert_eq!(scores(&store, &own, &ids).await, [Some(50), Some(1)]);

    let atomic = store.bulk(&own, [second, foreign]).transactional();
    let atomic_err = atomic
        .update_with_report(&json!({"score": 70}))
        .await
        .unwrap_err();
    assert_eq!(atomic_err.kind(), ResourceErrorKind::NotFound);
    assert_eq!(
        atomic_err.bulk_report(),
        Some(&crate::fly::BulkReport::rolled_back_at(
            foreign.to_string(),
            0
        ))
    );
    assert_eq!(scores(&store, &own, &ids).await, [Some(50), Some(1)]);

    // 保留旧 bulk().update() 的 StoreError::Database(_) 原始错误变体（未建表库触发数据库错误）。
    let empty_db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    let empty_store = notes(empty_db, Arc::new(AtomicBool::new(true)));
    let raw_db_err = empty_store.bulk(&own, [first]).delete().await.unwrap_err();
    assert!(
        matches!(raw_db_err, crate::fly::seaorm::StoreError::Database(_)),
        "expected StoreError::Database, got {raw_db_err:?}"
    );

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
