use super::{DOCS, doc, editor, plain, seed};
use crate::seaorm::audit::{self, within_actor};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait,
    IntoActiveModel, TransactionTrait,
};
use serde_json::json;

/// 审计日志只经 `Value` 读取列中的密文文本，使用固定密文标记构造测试值。
pub(super) fn sealed(token: &str) -> crate::seaorm::Encrypted<String> {
    sea_orm::sea_query::ValueType::try_from(sea_orm::Value::from(token)).unwrap()
}

pub(super) async fn update_records_changed_columns_only(db: &DatabaseConnection) {
    let created = seed(db, 1).await;
    assert!(
        audit::history::<doc::Entity>(db, 1)
            .await
            .unwrap()
            .is_empty()
    );

    let mut renamed = created.into_active_model();
    renamed.title = Set("final".to_owned());
    renamed.body = Set("body".to_owned());
    let renamed = within_actor(editor("42"), renamed.update(db))
        .await
        .unwrap();
    let mut rotated = renamed.into_active_model();
    rotated.secret = Set("s2".to_owned());
    rotated.phone = Set(sealed("sealed-c2"));
    rotated.backup_phone = Set(Some(sealed("sealed-c3")));
    within_actor(editor("43"), rotated.update(db))
        .await
        .unwrap();

    let entries = audit::history::<doc::Entity>(db, 1).await.unwrap();
    assert_eq!(entries.len(), 2, "{entries:?}");
    let (newest, oldest) = (&entries[0], &entries[1]);
    assert_eq!(
        (newest.action.as_str(), newest.actor_id.as_deref()),
        ("update", Some("43"))
    );
    assert_eq!(
        newest.changes,
        json!({"before": {}, "after": {}, "redacted": ["secret", "phone", "backup_phone"]})
    );
    let written = newest.changes.to_string();
    assert!(!written.contains("s2") && !written.contains("sealed-c"));
    assert_eq!(
        (
            oldest.kind.as_str(),
            oldest.subject.as_str(),
            oldest.subject_id.as_str()
        ),
        ("entity", DOCS, "1")
    );
    assert_eq!(
        (oldest.actor_type.as_str(), oldest.actor_id.as_deref()),
        ("admin", Some("42"))
    );
    assert_eq!(
        oldest.changes,
        json!({"before": {"title": "draft"}, "after": {"title": "final"}, "redacted": []})
    );
    assert!(newest.created_at >= oldest.created_at);
}

pub(super) async fn rolled_back_updates_leave_no_history(db: &DatabaseConnection) {
    let created = seed(db, 2).await;
    let transaction = db.begin().await.unwrap();
    let mut renamed = created.into_active_model();
    renamed.title = Set("rolled back".to_owned());
    renamed.update(&transaction).await.unwrap();
    transaction.rollback().await.unwrap();

    assert!(
        audit::history::<doc::Entity>(db, 2)
            .await
            .unwrap()
            .is_empty()
    );
    let stored = doc::Entity::find_by_id(2).one(db).await.unwrap().unwrap();
    assert_eq!(stored.title, "draft");
}

pub(super) async fn deletes_record_the_row_before_it_goes(db: &DatabaseConnection) {
    seed(db, 3).await;
    seed(db, 4).await;
    let both = doc::Column::Id.is_in([3_i64, 4]);
    let deleted = audit::soft_delete::<doc::Entity>(db, both.clone());
    within_actor(editor("44"), deleted).await.unwrap();
    let restored = audit::restore::<doc::Entity>(db, doc::Column::Id.eq(3_i64));
    within_actor(editor("45"), restored).await.unwrap();
    audit::force_delete::<doc::Entity>(db, doc::Column::Id.eq(3_i64))
        .await
        .unwrap();

    let entries = audit::history::<doc::Entity>(db, 3).await.unwrap();
    let actions: Vec<_> = entries.iter().map(|entry| entry.action.as_str()).collect();
    assert_eq!(actions, ["force_delete", "restore", "delete"]);
    let row = json!({"id": 3, "title": "draft", "body": "body"});
    assert_eq!(entries[2].changes["before"], row);
    assert_eq!(
        entries[2].changes["redacted"],
        json!(["secret", "phone", "backup_phone"])
    );
    assert_eq!(entries[2].actor_id.as_deref(), Some("44"));
    assert_eq!(entries[1].changes["before"], json!({}));
    assert_eq!(entries[0].changes["before"], row);
    assert_eq!(entries[0].actor_type, "system");
    assert_eq!(entries[0].actor_id, None);

    let other = audit::history::<doc::Entity>(db, 4).await.unwrap();
    assert_eq!(other.len(), 1, "soft_delete writes one line per row");
}

pub(super) async fn entities_without_history_write_no_lines(db: &DatabaseConnection) {
    let created = seed(db, 5).await;
    let mut renamed = plain::Entity::find_by_id(created.id)
        .one(db)
        .await
        .unwrap()
        .unwrap()
        .into_active_model();
    renamed.title = Set("untracked".to_owned());
    renamed.update(db).await.unwrap();
    audit::soft_delete::<plain::Entity>(db, plain::Column::Id.eq(5_i64))
        .await
        .unwrap();
    let lines = crate::seaorm::audit::history::row::Entity::find()
        .all(db)
        .await
        .unwrap();
    assert!(lines.is_empty(), "{lines:?}");
}
