use super::*;
use sea_orm::{
    sea_query::{LockBehavior, LockType},
    DatabaseBackend, QuerySelect, TransactionTrait,
};
use std::time::{Duration, Instant};

pub(in super::super) async fn parent_lock(db: &DatabaseConnection) {
    if db.get_database_backend() == DatabaseBackend::Sqlite {
        return;
    }
    let store = notes(db.clone(), Arc::new(AtomicBool::new(true)));
    let relation = items(&store, Arc::new(AtomicBool::new(true)));
    let viewer = viewer("relation-lock");
    let owner_id = owner(&store, viewer.tenant().unwrap(), "Locked owner").await;
    let free = free_item(db, viewer.tenant().unwrap(), "Waiting child").await;
    let blocker = db.begin().await.unwrap();
    item::Entity::find_by_id(free.id)
        .lock_exclusive()
        .one(&blocker)
        .await
        .unwrap()
        .unwrap();
    let worker = tokio::spawn(async move { relation.associate(&viewer, owner_id, free.id).await });
    let started = Instant::now();
    let mut parent_protected = false;
    while started.elapsed() < Duration::from_secs(5) && !worker.is_finished() {
        let transaction = db.begin().await.unwrap();
        let probe = note::Entity::find_by_id(owner_id)
            .lock_with_behavior(LockType::Update, LockBehavior::Nowait)
            .one(&transaction)
            .await;
        transaction.rollback().await.unwrap();
        if probe.is_err() {
            parent_protected = true;
            break;
        }
        tokio::task::yield_now().await;
    }
    blocker.commit().await.unwrap();
    worker.await.unwrap().unwrap();
    assert!(
        parent_protected,
        "owner stayed writable while a relation mutation waited on its child"
    );
    let transaction = db.begin().await.unwrap();
    note::Entity::find_by_id(owner_id)
        .lock_with_behavior(LockType::Update, LockBehavior::Nowait)
        .one(&transaction)
        .await
        .unwrap()
        .unwrap();
    note::Entity::update_many()
        .col_expr(
            note::Column::TenantId,
            sea_orm::sea_query::Expr::val("relation-lock-moved"),
        )
        .filter(note::Column::Id.eq(owner_id))
        .exec(&transaction)
        .await
        .unwrap();
    transaction.commit().await.unwrap();
    assert_eq!(
        item::Entity::find_by_id(free.id)
            .one(db)
            .await
            .unwrap()
            .unwrap()
            .note_id,
        Some(owner_id)
    );
}
