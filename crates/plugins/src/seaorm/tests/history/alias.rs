//! 经类型别名声明的加密列：字段上看不到 `Encrypted`，变更记录照样只记列名。

use super::{editor, sealed, seed, DOCS};
use crate::seaorm::audit::{self, within_actor};
use sea_orm::{ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait, IntoActiveModel};
use serde_json::json;

pub(super) type Phone = crate::seaorm::Encrypted<String>;
pub(super) type MaybePhone = Option<Phone>;

/// 与 `doc` 同一张表，加密列只经别名声明。
pub(super) mod aliased {
    use super::{MaybePhone, Phone};
    use sea_orm::entity::prelude::*;

    #[crate::seaorm::audit(history)]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_history_docs")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub title: String,
        pub body: String,
        pub secret: String,
        #[sea_orm(column_type = "Text")]
        pub phone: Phone,
        #[sea_orm(column_type = "Text", nullable)]
        pub backup_phone: MaybePhone,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
}

#[test]
fn encrypted_columns_are_recognised_by_type() {
    use crate::seaorm::audit::Audited;
    use aliased::Column;
    let columns = [
        Column::Phone,
        Column::BackupPhone,
        Column::Secret,
        Column::Title,
    ];
    let found = columns.map(<aliased::Entity as Audited>::is_encrypted);
    assert_eq!(found, [true, true, false, false]);
    assert!(<aliased::Entity as Audited>::REDACTED.is_empty());
    let spelled = [super::doc::Column::Phone, super::doc::Column::BackupPhone];
    assert_eq!(
        spelled.map(<super::doc::Entity as Audited>::is_encrypted),
        [true, true]
    );
}

pub(super) async fn aliased_encrypted_columns_record_only_their_names(db: &DatabaseConnection) {
    seed(db, 6).await;
    let stored = aliased::Entity::find_by_id(6)
        .one(db)
        .await
        .unwrap()
        .unwrap();
    let mut rotated = stored.into_active_model();
    rotated.phone = Set(sealed("sealed-a2"));
    rotated.backup_phone = Set(Some(sealed("sealed-a3")));
    within_actor(editor("46"), rotated.update(db))
        .await
        .unwrap();
    let deleted = audit::soft_delete::<aliased::Entity>(db, aliased::Column::Id.eq(6_i64));
    deleted.await.unwrap();

    let entries = audit::history::<aliased::Entity>(db, 6).await.unwrap();
    let actions: Vec<_> = entries.iter().map(|entry| entry.action.as_str()).collect();
    assert_eq!(actions, ["delete", "update"], "{entries:?}");
    assert_eq!(entries[0].subject, DOCS);
    assert_eq!(
        entries[0].changes["before"],
        json!({"id": 6, "title": "draft", "body": "body", "secret": "s1"})
    );
    assert_eq!(
        entries[0].changes["redacted"],
        json!(["phone", "backup_phone"])
    );
    assert_eq!(
        entries[1].changes,
        json!({"before": {}, "after": {}, "redacted": ["phone", "backup_phone"]})
    );
    for entry in &entries {
        assert!(!entry.changes.to_string().contains("sealed-"), "{entry:?}");
    }
}
