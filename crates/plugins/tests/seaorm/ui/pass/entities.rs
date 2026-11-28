use kxed_plugins::seaorm::audit::{DateTimeUtc, Uuid};
use kxed_plugins::seaorm::RouteBinding;

mod account {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[kxed_plugins::seaorm::audit]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "accounts", rename_all = "camelCase")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub display_name: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
}

mod ticket {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[kxed_plugins::seaorm::audit(id = Uuid)]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "tickets")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: Uuid,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
}

mod note {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[kxed_plugins::seaorm::audit(behavior = false, id = String)]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "notes")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    #[async_trait::async_trait]
    impl ActiveModelBehavior for ActiveModel {
        async fn before_save<C>(self, _db: &C, insert: bool) -> Result<Self, DbErr>
        where
            C: ConnectionTrait,
        {
            kxed_plugins::seaorm::audit::before_save(self, insert)
        }
    }
}

/// `#[lock_version]` 写在 `#[tenant]` 之上时同样生成带租户参数的 `update_checked`；不写 `column` 的 `#[tenant]` 取 `tenant_id` 列。
mod revision {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};
    use kxed_plugins::seaorm::tenant::TenantId;

    #[kxed_plugins::seaorm::lock_version(column = "revision")]
    #[kxed_plugins::seaorm::tenant]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "revisions")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub tenant_id: i64,
        pub revision: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}

    pub async fn edit(
        tenant: &TenantId,
        db: &DatabaseConnection,
        change: ActiveModel,
    ) -> Result<Model, kxed_core::AppErr> {
        change.update_checked(tenant, db).await
    }
}

/// 三个宏叠加、`#[audit]` 写在最上面：仍只生成一份 `RouteBinding`，`param` 写在 `#[tenant]` 上。
mod entry {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[kxed_plugins::seaorm::audit]
    #[kxed_plugins::seaorm::lock_version]
    #[kxed_plugins::seaorm::tenant(param = "entry")]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "entries")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub tenant_id: String,
        pub lock_version: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
}

/// `#[tenant]` 写在上面时 `#[audit(history)]` 被它取走一起展开，字段上的 `#[audit(redact)]` 不留给 `DeriveEntityModel`；`#[sea_orm(ignore)]` 的字段没有 `Column` 变体，不参与加密列判断。
mod ledger {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[kxed_plugins::seaorm::tenant]
    #[kxed_plugins::seaorm::audit(history)]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "ledgers")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub tenant_id: String,
        #[audit(redact)]
        pub account_number: String,
        #[sea_orm(ignore)]
        pub note: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
}

/// 写了 `enum_name` 的字段以它为 `Column` 变体名，租户列也一样。
mod heading {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[kxed_plugins::seaorm::tenant]
    #[kxed_plugins::seaorm::audit(history)]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "headings")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        #[sea_orm(enum_name = "Owner")]
        pub tenant_id: String,
        #[audit(redact)]
        #[sea_orm(enum_name = "Caption")]
        pub title: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
}

/// raw ident 字段的变体名去掉 `r#` 后再转驼峰。
mod kind {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[kxed_plugins::seaorm::audit(history)]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kinds")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        #[audit(redact)]
        pub r#type: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
}

macro_rules! audit_fields {
    ($name:ident, $model:ty, $id:ty) => {
        fn $name(
            model: $model,
        ) -> (
            [DateTimeUtc; 2],
            [$id; 2],
            [String; 2],
            (Option<DateTimeUtc>, Option<$id>, Option<String>),
        ) {
            (
                [model.created_at, model.updated_at],
                [model.created_by_id, model.updated_by_id],
                [model.created_by_type, model.updated_by_type],
                (model.deleted_at, model.deleted_by_id, model.deleted_by_type),
            )
        }
    };
}

audit_fields!(account_fields, account::Model, i64);
audit_fields!(ticket_fields, ticket::Model, Uuid);
audit_fields!(note_fields, note::Model, String);

#[test]
fn compiles_and_runs() {
    let _ = (account_fields, ticket_fields, note_fields);
    assert_eq!(<entry::Entity as RouteBinding>::PARAM, Some("entry"));
    assert_eq!(<account::Entity as RouteBinding>::PARAM, None);
    use kxed_plugins::seaorm::audit::Audited;
    let declared = [ledger::Entity::HISTORY, account::Entity::HISTORY];
    assert_eq!(declared, [true, false]);
    assert!(matches!(
        <ledger::Entity as Audited>::REDACTED,
        [ledger::Column::AccountNumber]
    ));
    assert!(matches!(
        <heading::Entity as Audited>::REDACTED,
        [heading::Column::Caption]
    ));
    assert!(matches!(
        <kind::Entity as Audited>::REDACTED,
        [kind::Column::Type]
    ));
}
