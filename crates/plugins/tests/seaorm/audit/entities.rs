use kxed_plugins::seaorm::audit::{self, Actor, ActorIdKind};
use kxed_plugins::seaorm::sea_orm::sea_query::{ColumnDef, Table};
use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, Database, DatabaseConnection, EntityTrait};

/// `rename_all` 不能改动审计列名，否则按 `AUDIT_COLUMNS` 建的表查不到这些列。
pub mod post {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*, ActiveValue::Set};

    #[kxed_plugins::seaorm::audit]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_audit_posts", rename_all = "camelCase")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub title: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    pub fn draft(id: i64, title: &str) -> ActiveModel {
        ActiveModel {
            id: Set(id),
            title: Set(title.to_owned()),
            ..Default::default()
        }
    }
}

pub mod ticket {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*, ActiveValue::Set};

    #[kxed_plugins::seaorm::audit(id = Uuid)]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_audit_tickets")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub title: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    pub fn draft(id: i64) -> ActiveModel {
        ActiveModel {
            id: Set(id),
            title: Set("ticket".to_owned()),
            ..Default::default()
        }
    }
}

/// `behavior = false` 时由应用自己的 `ActiveModelBehavior` 调用同一组盖章函数。
pub mod note {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*, ActiveValue::Set};

    #[kxed_plugins::seaorm::audit(id = String, behavior = false)]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_audit_notes")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub title: String,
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

        async fn before_delete<C>(self, _db: &C) -> Result<Self, DbErr>
        where
            C: ConnectionTrait,
        {
            kxed_plugins::seaorm::audit::before_delete(self)
        }
    }

    pub fn draft(id: i64) -> ActiveModel {
        ActiveModel {
            id: Set(id),
            title: Set("note".to_owned()),
            ..Default::default()
        }
    }
}

/// 含有存量记录的业务表，通过 `audit::add_columns` 追加九个审计列。
pub mod existing {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[kxed_plugins::seaorm::audit]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_audit_existing")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub title: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
}

const TABLES: [(&str, ActorIdKind); 3] = [
    ("kxed_audit_posts", ActorIdKind::BigInt),
    ("kxed_audit_tickets", ActorIdKind::Uuid),
    ("kxed_audit_notes", ActorIdKind::Varchar(255)),
];

pub fn actor(actor_type: &str, id: &str) -> Actor {
    Actor::new(actor_type, id).unwrap()
}

pub async fn stored_post(db: &DatabaseConnection, id: i64) -> post::Model {
    post::Entity::find_by_id(id).one(db).await.unwrap().unwrap()
}

#[cfg(feature = "seaorm-sqlite")]
pub async fn sqlite() -> DatabaseConnection {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    create(&db).await;
    db
}

#[cfg(any(feature = "seaorm-postgres", feature = "seaorm-mysql"))]
pub async fn shared() -> DatabaseConnection {
    let url =
        std::env::var("KXED_TEST_SEAORM_DATABASE_URL").expect("set KXED_TEST_SEAORM_DATABASE_URL");
    assert!(
        url.starts_with("postgres://")
            || url.starts_with("postgresql://")
            || url.starts_with("mysql://")
    );
    let db = Database::connect(url).await.unwrap();
    if let Ok(expected) = std::env::var("KXED_TEST_SEAORM_DIALECT") {
        let dialect = kxed_plugins::seaorm::dialect(&db).await.unwrap();
        assert_eq!(format!("{dialect:?}"), expected);
    }
    db
}

/// 审计列只用 `audit::columns` 建，时刻、id 类型与默认值都来自它。
pub async fn create(db: &DatabaseConnection) {
    drop_tables(db).await;
    let dialect = kxed_plugins::seaorm::dialect(db).await.unwrap();
    for (table, kind) in TABLES {
        let mut statement = Table::create();
        statement
            .table(table)
            .col(ColumnDef::new("id").big_integer().not_null().primary_key())
            .col(ColumnDef::new("title").string_len(64).not_null());
        for column in audit::columns(dialect, kind) {
            statement.col(column);
        }
        db.execute(&statement).await.unwrap();
    }
}

pub async fn drop_tables(db: &DatabaseConnection) {
    for (table, _) in TABLES {
        let statement = Table::drop().table(table).if_exists().to_owned();
        db.execute(&statement).await.unwrap();
    }
}
