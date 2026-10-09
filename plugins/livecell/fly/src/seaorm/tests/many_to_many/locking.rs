use super::*;
use sea_orm::{
    sea_query::{LockBehavior, LockType},
    ConnectOptions, DatabaseBackend, QuerySelect, TransactionTrait,
};
use std::time::{Duration, Instant};

/// 只防挂死：等连接的写入会先按 2s acquire_timeout 以错误返回；本 crate 不依赖 kxed-core，拿不到 EVENT_LIMIT。
const HANG_GUARD: Duration = Duration::from_secs(10);

/// 池里只有一条连接：冷 store 的 attach 与 create 若在事务内才查 VERSION()，会等满 acquire_timeout 后失败。
pub(in super::super) async fn single_connection_writes(url: &str) {
    if url.starts_with("sqlite:") {
        return;
    }
    let mut options = ConnectOptions::new(url);
    options
        .max_connections(1)
        .min_connections(1)
        .acquire_timeout(Duration::from_secs(2));
    let db = Database::connect(options).await.unwrap();
    let viewer = viewer("many-single-connection");
    let owner = owner(&db, &viewer, "Single").await;
    let tag = tags(&db)
        .create(&viewer, &json!({"name":"Single"}))
        .await
        .unwrap();
    let attached = tokio::time::timeout(
        HANG_GUARD,
        relation(&db, admitted()).attach(&viewer, owner, tag.0, &json!({"rank":1})),
    )
    .await;
    assert!(matches!(attached, Ok(Ok(_))), "cold attach: {attached:?}");
    let created = tokio::time::timeout(
        HANG_GUARD,
        relation(&db, admitted()).create(
            &viewer,
            owner,
            &json!({"name":"Single created"}),
            &json!({"rank":2}),
        ),
    )
    .await;
    assert!(matches!(created, Ok(Ok(_))), "cold create: {created:?}");
    db.close().await.unwrap();
}

/// 两个写者在同一目标与同一中间行上排队：先共享锁再写同一行时，数据库会判死锁
/// 并中止其中一方，调用方拿到 Failed。blocker 让两个写者在同一时刻越过目标锁。
pub(in super::super) async fn concurrent_writers(db: &DatabaseConnection) {
    if db.get_database_backend() == DatabaseBackend::Sqlite {
        return;
    }
    let relation = relation(db, admitted());
    let viewer = viewer("many-writers");
    let first = owner(db, &viewer, "First").await;
    let second = owner(db, &viewer, "Second").await;
    let tag = tags(db)
        .create(&viewer, &json!({"name":"Shared"}))
        .await
        .unwrap();
    for owner in [first, second] {
        relation
            .attach(&viewer, owner, tag.0, &json!({"rank":1}))
            .await
            .unwrap();
    }
    for round in 0..3_i64 {
        let blocker = db.begin().await.unwrap();
        tag::Entity::find_by_id(tag.0)
            .lock_exclusive()
            .one(&blocker)
            .await
            .unwrap()
            .unwrap();
        let pivots = [0, 1].map(|index| {
            let (relation, viewer) = (relation.clone(), viewer.clone());
            tokio::spawn(async move {
                let pivot = json!({"rank": round * 10 + index});
                relation.update_pivot(&viewer, first, tag.0, &pivot).await
            })
        });
        let targets = [first, second].map(|owner| {
            let (relation, viewer) = (relation.clone(), viewer.clone());
            tokio::spawn(async move {
                let data = json!({"name": format!("Shared {round} {owner}")});
                relation
                    .update(&viewer, owner, tag.0, &data, &json!({"rank":round}))
                    .await
            })
        });
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(200) {
            tokio::task::yield_now().await;
        }
        blocker.commit().await.unwrap();
        for worker in pivots.into_iter().chain(targets) {
            worker
                .await
                .unwrap()
                .expect("concurrent writers queue on row locks instead of deadlocking");
        }
    }
}

pub(in super::super) async fn target_lock(db: &DatabaseConnection) {
    if db.get_database_backend() == DatabaseBackend::Sqlite {
        return;
    }
    let relation = relation(db, admitted());
    let viewer = viewer("many-lock");
    let owner = owner(db, &viewer, "Owner").await;
    let tag = tags(db)
        .create(&viewer, &json!({"name":"Target"}))
        .await
        .unwrap();
    let pivot = relation
        .attach(&viewer, owner, tag.0, &json!({"rank":1}))
        .await
        .unwrap();
    let blocker = db.begin().await.unwrap();
    note_tag::Entity::find_by_id(pivot.0)
        .lock_exclusive()
        .one(&blocker)
        .await
        .unwrap()
        .unwrap();
    let worker = tokio::spawn(async move {
        relation
            .update_pivot(&viewer, owner, tag.0, &json!({"rank":2}))
            .await
    });
    let started = Instant::now();
    let mut target_protected = false;
    while started.elapsed() < Duration::from_secs(5) && !worker.is_finished() {
        let probe = db.begin().await.unwrap();
        let result = tag::Entity::find_by_id(tag.0)
            .lock_with_behavior(LockType::Update, LockBehavior::Nowait)
            .one(&probe)
            .await;
        probe.rollback().await.unwrap();
        if result.is_err() {
            target_protected = true;
            break;
        }
        tokio::task::yield_now().await;
    }
    blocker.commit().await.unwrap();
    worker.await.unwrap().unwrap();
    assert!(
        target_protected,
        "related record stayed writable while its pivot mutation was waiting"
    );
    let transaction = db.begin().await.unwrap();
    tag::Entity::find_by_id(tag.0)
        .lock_with_behavior(LockType::Update, LockBehavior::Nowait)
        .one(&transaction)
        .await
        .unwrap()
        .unwrap();
    tag::Entity::update_many()
        .col_expr(
            tag::Column::TenantId,
            sea_orm::sea_query::Expr::val("many-lock-transferred"),
        )
        .filter(tag::Column::Id.eq(tag.0))
        .exec(&transaction)
        .await
        .unwrap();
    transaction.commit().await.unwrap();
    assert_eq!(
        note_tag::Entity::find_by_id(pivot.0)
            .one(db)
            .await
            .unwrap()
            .unwrap()
            .rank,
        2
    );
}
