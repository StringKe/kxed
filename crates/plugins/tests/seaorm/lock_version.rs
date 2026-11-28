//! `#[lock_version]` 乐观锁合同：两份同版本副本先后提交，后到的返回 409 `database_version_conflict` 且不写入；与审计盖章共存。
#![cfg(feature = "seaorm-sqlite")]

use kxed_core::{CallFailure, FailureClass, StatusCode};
use kxed_plugins::seaorm::audit::{self, ActorIdKind};
use kxed_plugins::seaorm::lock_version::{self, VERSION_CONFLICT};
use kxed_plugins::seaorm::sea_orm::sea_query::{ColumnDef, Table};
use kxed_plugins::seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, Database, DatabaseConnection,
    EntityTrait, IntoActiveModel,
};

mod post {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[kxed_plugins::seaorm::audit]
    #[kxed_plugins::seaorm::lock_version]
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
    let dialect = kxed_plugins::seaorm::dialect(&db).await.unwrap();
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

/// 缺版本值是调用写法错误，溢出是库里的值违反不变量：重试都不会变，分类是 `Settled`。
#[tokio::test]
async fn a_missing_or_exhausted_version_is_settled() {
    let db = database().await;
    let unversioned = post::ActiveModel {
        id: Set(1),
        title: Set("posted".to_owned()),
        ..Default::default()
    };
    let wiring = unversioned.update_checked(&db).await.unwrap_err();
    assert_eq!(wiring.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(wiring.class(), FailureClass::Settled);
    assert!(!wiring.may_have_executed());

    let exhausted = post::ActiveModel {
        id: Set(2),
        title: Set("draft".to_owned()),
        lock_version: Set(i64::MAX),
        ..Default::default()
    };
    let exhausted = exhausted.insert(&db).await.unwrap().into_active_model();
    let invariant = exhausted.update_checked(&db).await.unwrap_err();
    assert_eq!(invariant.class(), FailureClass::Settled);
    assert!(invariant.may_have_executed());
}
