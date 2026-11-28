//! `update_checked` 在真实库上的乐观锁：两份同版本副本先后提交，后到的返回 409 `database_version_conflict` 且不写入，行删除后同样返回 409。
//! PostgreSQL 的 UPDATE 带 RETURNING，MySQL 与 TiDB 先 UPDATE 再按主键回读，0 行更新在两条路径上都必须报冲突。

use super::server;
use crate::seaorm::lock_version::{update_checked, VERSION_CONFLICT};
use kxed_core::StatusCode;
use sea_orm::sea_query::{ColumnDef, Table};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ConnectionTrait, Database, EntityTrait, IntoActiveModel,
};

const TABLE: &str = "kxed_lock_version_posts";

mod post {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_lock_version_posts")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub title: String,
        pub lock_version: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}

    // 与 `#[lock_version]` 生成的实现相同；crate 自己的用例不经过宏的路径解析。
    impl crate::seaorm::lock_version::LockVersion for Entity {
        const VERSION: Column = Column::LockVersion;
    }
}

#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn stale_lock_versions_are_refused_on_a_real_database() {
    let db = Database::connect(server()).await.unwrap();
    let drop = Table::drop().table(TABLE).if_exists().to_owned();
    db.execute(&drop).await.unwrap();
    let mut create = Table::create();
    create
        .table(TABLE)
        .col(ColumnDef::new("id").big_integer().not_null().primary_key())
        .col(ColumnDef::new("title").string_len(64).not_null())
        .col(ColumnDef::new("lock_version").big_integer().not_null());
    db.execute(&create).await.unwrap();

    let draft = post::ActiveModel {
        id: Set(1),
        title: Set("draft".to_owned()),
        lock_version: Set(0),
    };
    let created = draft.insert(&db).await.unwrap();
    let mut first = created.clone().into_active_model();
    let mut second = created.into_active_model();
    first.title = Set("first".to_owned());
    second.title = Set("second".to_owned());

    let saved = update_checked(&db, first).await.unwrap();
    assert_eq!((saved.title.as_str(), saved.lock_version), ("first", 1));
    let error = update_checked(&db, second).await.unwrap_err();
    assert_eq!(
        (error.status(), error.code()),
        (StatusCode::CONFLICT, Some(VERSION_CONFLICT))
    );
    let stored = post::Entity::find_by_id(1_i64).one(&db).await.unwrap();
    assert_eq!(
        stored,
        Some(saved.clone()),
        "the refused update wrote nothing"
    );

    post::Entity::delete_by_id(1_i64).exec(&db).await.unwrap();
    let error = update_checked(&db, saved.into_active_model())
        .await
        .unwrap_err();
    assert_eq!(error.code(), Some(VERSION_CONFLICT));

    db.execute(&drop).await.unwrap();
    db.close().await.unwrap();
}
