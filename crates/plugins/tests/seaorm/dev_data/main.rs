//! `PaginateJson` 与 `testing::Factory` 的公开合同，在 SQLite 内存库上运行；真实库上的翻页见 `src/testing/tests.rs`。
#![cfg(feature = "seaorm-sqlite")]

#[cfg(feature = "testing")]
mod factory;
mod paginate;

use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, Database, DatabaseConnection};

pub mod note {
    use kxed_plugins::seaorm::audit::DateTimeUtc;
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "notes")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub title: String,
        pub written_at: DateTimeUtc,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

/// 内存库只有一条连接，每个用例一个新库。
pub async fn database() -> DatabaseConnection {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    db.execute_unprepared(
        "CREATE TABLE notes (id INTEGER NOT NULL PRIMARY KEY, title TEXT NOT NULL, written_at TEXT NOT NULL)",
    )
    .await
    .unwrap();
    db
}
