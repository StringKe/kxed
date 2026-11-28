#![cfg(feature = "seaorm-sqlite")]

use crate::seaorm::audit::{self, within_actor, Actor, ActorIdKind, SqlDialect};
use sea_orm::sea_query::{ColumnDef, Expr, Table};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, Database, DatabaseConnection, EntityTrait,
    QueryFilter, QueryOrder,
};
use std::time::Duration;

mod note {
    use sea_orm::entity::prelude::*;

    #[crate::seaorm::audit]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_prune_notes")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
}

const DAY: Duration = Duration::from_secs(86_400);

async fn notes() -> DatabaseConnection {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let mut create = Table::create();
    create
        .table("kxed_prune_notes")
        .col(ColumnDef::new("id").big_integer().not_null().primary_key());
    for column in audit::columns(SqlDialect::Sqlite, ActorIdKind::BigInt) {
        create.col(column);
    }
    db.execute(&create).await.unwrap();
    let admin = Actor::new("admin", "42").unwrap();
    for id in 1..=13_i64 {
        let draft = note::ActiveModel {
            id: sea_orm::ActiveValue::Set(id),
            ..Default::default()
        };
        within_actor(admin.clone(), draft.insert(&db))
            .await
            .unwrap();
    }
    db
}

/// 1..=10 删于两天前，11 刚删，12 与 13 未删。
async fn deleted_two_days_ago(db: &DatabaseConnection) {
    audit::soft_delete::<note::Entity>(db, note::Column::Id.lte(11_i64))
        .await
        .unwrap();
    let old = audit::now() - 2 * DAY;
    note::Entity::update_many()
        .col_expr(note::Column::DeletedAt, Expr::val(old))
        .filter(note::Column::Id.lte(10_i64))
        .exec(db)
        .await
        .unwrap();
}

async fn remaining(db: &DatabaseConnection) -> Vec<i64> {
    let rows = note::Entity::find()
        .order_by_asc(note::Column::Id)
        .all(db)
        .await
        .unwrap();
    rows.into_iter().map(|row| row.id).collect()
}

#[tokio::test]
async fn prune_deletes_expired_rows_in_batches_and_keeps_the_rest() {
    let db = notes().await;
    deleted_two_days_ago(&db).await;
    let pruned = audit::prune_deleted::<note::Entity>(&db, DAY, 4)
        .await
        .unwrap();
    assert_eq!(pruned, 10);
    assert_eq!(remaining(&db).await, [11, 12, 13]);

    let again = audit::prune_deleted::<note::Entity>(&db, DAY, 4)
        .await
        .unwrap();
    assert_eq!(again, 0, "a second run finds nothing left to prune");
}

/// 行数正好是批大小的整数倍时多跑一批空批次后停下，总数不重复计算。
#[tokio::test]
async fn prune_counts_exact_multiples_of_the_batch_size_once() {
    let db = notes().await;
    deleted_two_days_ago(&db).await;
    let shared = std::sync::Arc::new(db.clone());
    let pruned = audit::prune_deleted::<note::Entity>(&shared, DAY, 5)
        .await
        .unwrap();
    assert_eq!(pruned, 10);
    assert_eq!(remaining(&db).await, [11, 12, 13]);
}

#[tokio::test]
async fn prune_keeps_rows_deleted_within_the_retention() {
    let db = notes().await;
    deleted_two_days_ago(&db).await;
    let pruned = audit::prune_deleted::<note::Entity>(&db, 3 * DAY, 100)
        .await
        .unwrap();
    assert_eq!(pruned, 0);
    let unbounded = audit::prune_deleted::<note::Entity>(&db, Duration::MAX, 100)
        .await
        .unwrap();
    assert_eq!(
        unbounded, 0,
        "a retention beyond the clock range prunes nothing"
    );
    assert_eq!(remaining(&db).await.len(), 13);
}

#[tokio::test]
async fn prune_rejects_an_empty_batch() {
    let db = notes().await;
    let error = audit::prune_deleted::<note::Entity>(&db, DAY, 0)
        .await
        .unwrap_err();
    assert_eq!(error.status(), kxed_core::StatusCode::INTERNAL_SERVER_ERROR);
}
