//! `#[lock_version]` 的乐观锁合同：两份旧模型先后提交，后到的 409 `database_version_conflict` 且不写入；与审计盖章共存。
#![cfg(feature = "sqlite")]

use kxed_core::StatusCode;
use kxed_plugin_seaorm::audit::{self, ActorIdKind};
use kxed_plugin_seaorm::lock_version::{self, VERSION_CONFLICT};
use kxed_plugin_seaorm::sea_orm::sea_query::{ColumnDef, Table};
use kxed_plugin_seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, Database, DatabaseConnection,
    EntityTrait, IntoActiveModel,
};

mod post {
    use kxed_plugin_seaorm::sea_orm::{self, entity::prelude::*};

    #[kxed_plugin_seaorm::audit]
    #[kxed_plugin_seaorm::lock_version]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "posts")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub title: String,
        pub lock_version: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
}

async fn database() -> DatabaseConnection {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let dialect = kxed_plugin_seaorm::dialect(&db).await.unwrap();
    let mut table = Table::create();
    table
        .table("posts")
        .col(ColumnDef::new("id").big_integer().not_null().primary_key())
        .col(ColumnDef::new("title").string_len(64).not_null())
        .col(
            ColumnDef::new("lock_version")
                .big_integer()
                .not_null()
                .default(0),
        );
    for column in audit::columns(dialect, ActorIdKind::BigInt) {
        table.col(column);
    }
    db.execute(&table).await.unwrap();
    db
}

#[tokio::test]
async fn the_second_of_two_stale_updates_is_refused() {
    let db = database().await;
    let draft = post::ActiveModel {
        id: Set(1),
        title: Set("draft".to_owned()),
        lock_version: Set(0),
        ..Default::default()
    };
    let created = draft.insert(&db).await.unwrap();
    let mut first = created.clone().into_active_model();
    let mut second = created.clone().into_active_model();
    first.title = Set("first".to_owned());
    second.title = Set("second".to_owned());

    let saved = first.update_checked(&db).await.unwrap();
    assert_eq!((saved.title.as_str(), saved.lock_version), ("first", 1));
    assert_eq!(
        saved.created_at, created.created_at,
        "the audit stamp rules still apply"
    );
    let error = second.update_checked(&db).await.unwrap_err();
    assert_eq!(
        (error.status(), error.code()),
        (StatusCode::CONFLICT, Some(VERSION_CONFLICT))
    );

    // 表单回传的版本是客户端读到的那个，过期的版本同样被拒绝。
    let mut posted = post::ActiveModel {
        id: Set(1),
        title: Set("posted".to_owned()),
        ..Default::default()
    };
    posted.lock_version = Set(0);
    let error = posted.clone().update_checked(&db).await.unwrap_err();
    assert_eq!(error.code(), Some(VERSION_CONFLICT));
    posted.lock_version = Set(1);
    let current = posted.update_checked(&db).await.unwrap();
    assert_eq!(
        (current.title.as_str(), current.lock_version),
        ("posted", 2)
    );

    let stored = post::Entity::find_by_id(1_i64).one(&db).await.unwrap();
    assert_eq!(stored, Some(current));
}

#[tokio::test]
async fn a_deleted_record_is_stale_too() {
    let db = database().await;
    let draft = post::ActiveModel {
        id: Set(1),
        title: Set("draft".to_owned()),
        lock_version: Set(0),
        ..Default::default()
    };
    let created = draft.insert(&db).await.unwrap();
    audit::force_delete::<post::Entity>(&db, post::Column::Id.eq(1_i64))
        .await
        .unwrap();
    let error = lock_version::update_checked(&db, created.into_active_model())
        .await
        .unwrap_err();
    assert_eq!(error.code(), Some(VERSION_CONFLICT));
}
