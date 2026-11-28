//! `ColumnRule::lock_version` 的乐观锁：更新只在版本仍是读到的值时写入并加一，冲突、删除与越权各是各的错误，且不写入。

use super::*;
use crate::fly::ResourceErrorKind;
use models::ticket;

fn tickets(db: DatabaseConnection) -> SeaOrmStore<ticket::Entity> {
    SeaOrmStore::new(
        db,
        [
            ColumnRule::new(ticket::Column::Title).writable(),
            ColumnRule::new(ticket::Column::LockVersion).lock_version(),
        ],
        |viewer| async move {
            let tenant = viewer
                .tenant()
                .ok_or_else(|| ResourceError::denied("Tenant required"))?;
            Ok(DataScope::tenant(ticket::Column::TenantId, tenant))
        },
        |record: &ticket::Model| json!({"title": record.title, "lockVersion": record.lock_version}),
    )
    .unwrap()
}

async fn stored(store: &SeaOrmStore<ticket::Entity>, viewer: &Viewer, id: i64) -> ticket::Model {
    store.find(viewer, id).await.unwrap().unwrap()
}

pub(super) async fn optimistic_lock(db: &DatabaseConnection) {
    let store = tickets(db.clone());
    let alpha = viewer("version-alpha");
    let created = store
        .create(&alpha, &json!({"title": "Draft"}))
        .await
        .unwrap();
    let id = created.0;
    assert_eq!(stored(&store, &alpha, id).await.lock_version, 0);

    store
        .update(&alpha, id, &json!({"title": "First", "lockVersion": 0}))
        .await
        .unwrap();
    let after = stored(&store, &alpha, id).await;
    assert_eq!((after.title.as_str(), after.lock_version), ("First", 1));

    // 第二位编辑者仍拿着版本 0：不写入，版本不动。
    let stale = store
        .update(&alpha, id, &json!({"title": "Stale", "lockVersion": 0}))
        .await
        .unwrap_err();
    assert_eq!(
        ResourceError::from(stale),
        ResourceError::version_conflict()
    );
    let kept = stored(&store, &alpha, id).await;
    assert_eq!((kept.title.as_str(), kept.lock_version), ("First", 1));

    // 版本列不能经提交面改写。
    store
        .update(
            &alpha,
            id,
            &json!({"title": "Forged", "lockVersion": 1, "tenantId": "other"}),
        )
        .await
        .unwrap();
    assert_eq!(stored(&store, &alpha, id).await.lock_version, 2);

    for data in [
        json!({"title": "No version"}),
        json!({"title": "Text", "lockVersion": "2"}),
        json!({"title": "Max", "lockVersion": i64::MAX}),
    ] {
        let error: ResourceError = store.update(&alpha, id, &data).await.unwrap_err().into();
        assert_eq!(error.kind(), ResourceErrorKind::Invalid, "{data}");
    }

    // 别的租户拿到主键也只是找不到，不暴露版本冲突。
    let other = store
        .update(
            &viewer("version-beta"),
            id,
            &json!({"title": "Stolen", "lockVersion": 2}),
        )
        .await
        .unwrap_err();
    assert_eq!(
        ResourceError::from(other).kind(),
        ResourceErrorKind::NotFound
    );

    store.delete(&alpha, id).await.unwrap();
    let gone = store
        .update(&alpha, id, &json!({"title": "Late", "lockVersion": 2}))
        .await
        .unwrap_err();
    assert_eq!(
        ResourceError::from(gone).kind(),
        ResourceErrorKind::NotFound
    );
}

pub(super) fn rejects_unusable_rules(db: &DatabaseConnection) {
    let rule = |rule: ColumnRule<ticket::Column>| {
        SeaOrmStore::<ticket::Entity>::new(
            db.clone(),
            [rule],
            |_| async { Ok(DataScope::global()) },
            |_: &ticket::Model| json!({}),
        )
        .is_err()
    };
    assert!(rule(
        ColumnRule::new(ticket::Column::LockVersion)
            .writable()
            .lock_version()
    ));
    assert!(rule(
        ColumnRule::new(ticket::Column::LockVersion)
            .lock_version()
            .create_only()
    ));
}
