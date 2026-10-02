use kxed_plugin_seaorm::audit::{DateTimeUtc, Uuid};

mod account {
    use kxed_plugin_seaorm::sea_orm::{self, entity::prelude::*};

    #[kxed_plugin_seaorm::audit]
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
    use kxed_plugin_seaorm::sea_orm::{self, entity::prelude::*};

    #[kxed_plugin_seaorm::audit(id = Uuid)]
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
    use kxed_plugin_seaorm::sea_orm::{self, entity::prelude::*};

    #[kxed_plugin_seaorm::audit(behavior = false, id = String)]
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
            kxed_plugin_seaorm::audit::before_save(self, insert)
        }
    }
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
}
