pub mod tag {
    use sea_orm::entity::prelude::*;
    use serde::{Deserialize, Serialize};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
    #[sea_orm(table_name = "kxed_fly_test_tags")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub tenant_id: String,
        pub name: String,
        #[sea_orm(default_value = "private")]
        pub secret: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

pub mod note_tag {
    use sea_orm::entity::prelude::*;
    use serde::{Deserialize, Serialize};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
    #[sea_orm(table_name = "kxed_fly_test_note_tags")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub tenant_id: String,
        pub note_id: i64,
        pub tag_id: i64,
        pub rank: i32,
        #[sea_orm(default_value = "linked")]
        pub label: String,
        #[sea_orm(default_value = "hidden")]
        pub secret: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {
        #[sea_orm(
            belongs_to = "super::super::super::models::note::Entity",
            from = "Column::NoteId",
            to = "super::super::super::models::note::Column::Id",
            on_delete = "Restrict"
        )]
        Note,
        #[sea_orm(
            belongs_to = "super::tag::Entity",
            from = "Column::TagId",
            to = "super::tag::Column::Id",
            on_delete = "Restrict"
        )]
        Tag,
    }

    impl ActiveModelBehavior for ActiveModel {}
}

pub mod entry_link {
    use sea_orm::entity::prelude::*;
    use serde::{Deserialize, Serialize};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
    #[sea_orm(table_name = "kxed_fly_test_entry_links")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub owner_tenant: String,
        #[sea_orm(primary_key, auto_increment = false)]
        pub owner_sequence: i32,
        #[sea_orm(primary_key, auto_increment = false)]
        pub related_tenant: String,
        #[sea_orm(primary_key, auto_increment = false)]
        pub related_sequence: i32,
        pub label: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {
        #[sea_orm(
            belongs_to = "super::super::super::models::entry::Entity",
            from = "(Column::OwnerTenant, Column::OwnerSequence)",
            to = "(super::super::super::models::entry::Column::TenantId, super::super::super::models::entry::Column::Sequence)",
            on_delete = "Restrict"
        )]
        Owner,
        #[sea_orm(
            belongs_to = "super::super::super::models::entry::Entity",
            from = "(Column::RelatedTenant, Column::RelatedSequence)",
            to = "(super::super::super::models::entry::Column::TenantId, super::super::super::models::entry::Column::Sequence)",
            on_delete = "Restrict"
        )]
        Related,
    }

    impl ActiveModelBehavior for ActiveModel {}
}
