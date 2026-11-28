pub mod ledger {
    use sea_orm::entity::prelude::*;
    use sea_orm::prelude::DateTimeUtc;
    use serde::{Deserialize, Serialize};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
    #[sea_orm(table_name = "kxed_fly_test_audit_ledgers")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub tenant_id: String,
        pub title: String,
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
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

pub mod ledger_line {
    use sea_orm::entity::prelude::*;
    use sea_orm::prelude::DateTimeUtc;
    use serde::{Deserialize, Serialize};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
    #[sea_orm(table_name = "kxed_fly_test_audit_ledger_lines")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub tenant_id: String,
        pub ledger_id: Option<i64>,
        pub title: String,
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
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

pub mod label {
    use sea_orm::entity::prelude::*;
    use sea_orm::prelude::DateTimeUtc;
    use serde::{Deserialize, Serialize};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
    #[sea_orm(table_name = "kxed_fly_test_audit_labels")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub tenant_id: String,
        pub name: String,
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
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

pub mod ledger_label {
    use sea_orm::entity::prelude::*;
    use sea_orm::prelude::DateTimeUtc;
    use serde::{Deserialize, Serialize};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
    #[sea_orm(table_name = "kxed_fly_test_audit_ledger_labels")]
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
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}
