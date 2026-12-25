//! 中间表启用审计、目标不审计：目标被物理删除时，当前中间行必须随之物理删除，否则它自己的外键会挡住本次删除。表带真实外键，SQLite 同样强制外键。

use super::*;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

pub mod plain_label {
    use sea_orm::entity::prelude::*;
    use serde::{Deserialize, Serialize};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
    #[sea_orm(table_name = "kxed_fly_test_audit_plain_labels")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub tenant_id: String,
        pub name: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

pub mod ledger_plain_label {
    use sea_orm::entity::prelude::*;
    use sea_orm::prelude::DateTimeUtc;
    use serde::{Deserialize, Serialize};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
    #[sea_orm(table_name = "kxed_fly_test_audit_ledger_plain_labels")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub tenant_id: String,
        pub ledger_id: i64,
        pub label_id: i64,
        pub rank: i32,
        pub created_at: DateTimeUtc,
        pub created_by_id: i64,
        pub created_by_type: String,
        pub updated_at: DateTimeUtc,
        pub updated_by_id: i64,
        pub updated_by_type: String,
        pub deleted_at: Option<DateTimeUtc>,
        pub deleted_by_id: Option<i64>,
        pub deleted_by_type: Option<String>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {
        #[sea_orm(
            belongs_to = "super::plain_label::Entity",
            from = "Column::LabelId",
            to = "super::plain_label::Column::Id"
        )]
        Label,
    }

    impl ActiveModelBehavior for ActiveModel {}
}

fn plain_labels(
    owner: &SeaOrmStore<ledger::Entity>,
) -> ManyToMany<ledger::Entity, plain_label::Entity, ledger_plain_label::Entity> {
    owner
        .has_many::<ledger_plain_label::Entity, _, _, _>(
            [(ledger::Column::Id, ledger_plain_label::Column::LedgerId)],
            [ColumnRule::new(ledger_plain_label::Column::Rank).writable()],
            |viewer| async move {
                Ok(DataScope::tenant(
                    ledger_plain_label::Column::TenantId,
                    viewer.tenant().unwrap(),
                ))
            },
            |record| json!({"rank":record.rank}),
        )
        .unwrap()
        .with_audit(recorder())
        .unwrap()
        .many_to_many::<plain_label::Entity, _, _, _>(
            [(plain_label::Column::Id, ledger_plain_label::Column::LabelId)],
            [ColumnRule::new(plain_label::Column::Name).writable()],
            |viewer| async move {
                Ok(DataScope::tenant(
                    plain_label::Column::TenantId,
                    viewer.tenant().unwrap(),
                ))
            },
            |record| json!({"name":record.name}),
        )
        .unwrap()
}

pub(in super::super) async fn unaudited_target_delete(db: &DatabaseConnection) {
    let viewer = actor("7", "purge");
    let owner = seed_ledger(db, "purge", "Owner").await;
    let relation = plain_labels(&ledgers(db).with_audit(recorder()).unwrap());
    let target = relation
        .create(&viewer, owner, &json!({"name":"Plain"}), &json!({"rank":1}))
        .await
        .unwrap();
    relation
        .delete(&viewer, owner, target.0)
        .await
        .expect("deleting an unaudited target removes its own link first");
    assert!(
        plain_label::Entity::find_by_id(target.0)
            .one(db)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        ledger_plain_label::Entity::find()
            .filter(ledger_plain_label::Column::LabelId.eq(target.0))
            .one(db)
            .await
            .unwrap()
            .is_none()
    );
}
