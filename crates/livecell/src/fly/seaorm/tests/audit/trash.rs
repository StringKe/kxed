use super::*;
use crate::sdui::{TableQuery, TableSort};

/// 删除状态筛选只改 `list` 的可见范围：缺省不变，记录带 `deleted_at`，写入与 `find` 仍够不到已删除的行。
pub(in super::super) async fn deleted_filter(db: &DatabaseConnection) {
    let member = actor("7", "audit-deleted-filter");
    let store = ledgers(db)
        .with_audit(recorder())
        .unwrap()
        .with_deleted_filter("deleted");
    let kept = store
        .create(&member, &json!({"title":"Kept"}))
        .await
        .unwrap()
        .0;
    let binned = store
        .create(&member, &json!({"title":"Binned"}))
        .await
        .unwrap()
        .0;
    store.delete(&member, binned).await.unwrap();
    let sorted = TableQuery::new().with_sort(TableSort::ascending("title"));
    let with = |value: &str| sorted.clone().with_filter("deleted", json!(value));
    let marks = |page: &RecordPage| -> Vec<bool> {
        page.records()
            .iter()
            .map(|record| record.value()["deleted_at"].is_string())
            .collect()
    };
    for (query, expected, deleted) in [
        (sorted.clone(), vec!["Kept"], vec![false]),
        (with("only"), vec!["Binned"], vec![true]),
        (with("all"), vec!["Binned", "Kept"], vec![true, false]),
    ] {
        let page = store.list(&member, &query).await.unwrap();
        assert_eq!(titles(&page), expected);
        assert_eq!(page.total(), Some(expected.len() as u64));
        assert_eq!(marks(&page), deleted);
    }
    let bin = store.list_deleted(&member, &with("all")).await.unwrap();
    assert_eq!(titles(&bin), ["Binned"]);
    assert_eq!(
        kind(store.list(&member, &with("nope")).await),
        ResourceErrorKind::Invalid
    );
    assert!(store.find(&member, binned).await.unwrap().is_none());
    assert_eq!(
        kind(
            store
                .update(&member, binned, &json!({"title":"Changed"}))
                .await
        ),
        ResourceErrorKind::NotFound
    );
    assert_eq!(
        kind(store.delete(&member, binned).await),
        ResourceErrorKind::NotFound
    );
    assert_eq!(
        kind(store.restore(&member, kept).await),
        ResourceErrorKind::NotFound
    );

    let closed = ledgers(db).with_audit(recorder()).unwrap();
    assert_eq!(
        kind(closed.list(&member, &with("all")).await),
        ResourceErrorKind::Denied
    );
    let page = closed.list(&member, &sorted).await.unwrap();
    assert!(page.records()[0].value().get("deleted_at").is_none());
}

/// 回收站只列本租户、`restrict` 之内的已删除行；恢复清空 `deleted_*`、写 `updated_*` 并保留 `created_*`，再次恢复、恢复未删除的行与别的租户的行都是 `NotFound`；没有审计的 store 没有回收站。
pub(in super::super) async fn trash_and_restore(db: &DatabaseConnection) {
    let tenant = "audit-trash";
    let member = actor("7", tenant);
    let store = ledgers(db).with_audit(recorder()).unwrap();
    let mut ids = Vec::new();
    for title in ["Kept", "Binned", "Also binned"] {
        ids.push(
            store
                .create(&member, &json!({"title":title}))
                .await
                .unwrap()
                .0,
        );
    }
    let foreign = actor("7", "audit-trash-foreign");
    let other = store
        .create(&foreign, &json!({"title":"Binned"}))
        .await
        .unwrap()
        .0;
    store.delete(&foreign, other).await.unwrap();
    for id in [ids[1], ids[2]] {
        store.delete(&actor("8", tenant), id).await.unwrap();
    }
    let sorted = TableQuery::new().with_sort(TableSort::ascending("title"));
    let bin = store.list_deleted(&member, &sorted).await.unwrap();
    assert_eq!(bin.total(), Some(2));
    assert_eq!(titles(&bin), ["Also binned", "Binned"]);
    let filtered = TableQuery::new().with_filter("title", json!("Binned"));
    assert_eq!(
        store
            .list_deleted(&member, &filtered)
            .await
            .unwrap()
            .total(),
        Some(1)
    );

    let before = ledger::Entity::find_by_id(ids[1])
        .one(db)
        .await
        .unwrap()
        .unwrap();
    store.restore(&actor("9", tenant), ids[1]).await.unwrap();
    let restored = ledger::Entity::find_by_id(ids[1])
        .one(db)
        .await
        .unwrap()
        .unwrap();
    assert!(restored.deleted_at.is_none() && restored.deleted_by_id.is_none());
    assert!(restored.deleted_by_type.is_none());
    assert_eq!(
        (restored.updated_by_id, restored.updated_by_type.as_str()),
        (9, "admin")
    );
    assert_eq!(
        (restored.created_by_id, restored.created_at),
        (before.created_by_id, before.created_at)
    );
    let listed = store.list(&member, &sorted).await.unwrap();
    assert_eq!(titles(&listed), ["Binned", "Kept"]);
    assert_eq!(
        titles(&store.list_deleted(&member, &sorted).await.unwrap()),
        ["Also binned"]
    );

    for id in [ids[1], ids[0], other] {
        assert_eq!(
            kind(store.restore(&member, id).await),
            ResourceErrorKind::NotFound
        );
    }
    let foreign_bin = store
        .list_deleted(&foreign, &TableQuery::new())
        .await
        .unwrap();
    assert_eq!(titles(&foreign_bin), ["Binned"]);

    let plain = ledgers(db);
    assert_eq!(
        kind(plain.list_deleted(&member, &TableQuery::new()).await),
        ResourceErrorKind::Failed
    );
    assert_eq!(
        kind(plain.restore(&member, ids[2]).await),
        ResourceErrorKind::Failed
    );
    let unaudited = super::super::notes(db.clone(), Arc::new(true.into()));
    let viewer = super::super::viewer(tenant);
    assert_eq!(
        kind(unaudited.list_deleted(&viewer, &TableQuery::new()).await),
        ResourceErrorKind::Failed
    );
}
