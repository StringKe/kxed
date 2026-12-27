use super::{
    BackfillGuard, BackfillGuardConfig, BackfillGuardDecision, DEFAULT_INSERT_CHUNK_SIZE,
    DEFAULT_MAX_SINGLE_BATCH_DURATION, DEFAULT_PRUNE_BATCH_SIZE, DEFAULT_PRUNE_PAUSE,
    DEFAULT_QUERY_IN_CHUNK_SIZE, DEFAULT_SLOW_BATCH_DURATION, DEFAULT_SLOW_BATCH_THRESHOLD,
    PruneOptions, SharedBackfillGuard, insert_many_chunked, prune_in_batches, query_in_chunks,
};
use sea_orm::Set;
use sea_orm::entity::prelude::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::time::Instant;

mod item {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "e4_batch_items")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub label: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

#[test]
fn conservative_defaults_protect_shared_tidb() {
    assert_eq!(DEFAULT_INSERT_CHUNK_SIZE, 200);
    assert_eq!(DEFAULT_QUERY_IN_CHUNK_SIZE, 500);
    assert_eq!(DEFAULT_PRUNE_BATCH_SIZE, 500);
    assert_eq!(DEFAULT_PRUNE_PAUSE, Duration::from_millis(50));
    let cfg = BackfillGuardConfig::default();
    assert_eq!(
        cfg.max_single_batch_duration,
        DEFAULT_MAX_SINGLE_BATCH_DURATION
    );
    assert_eq!(cfg.slow_batch_duration, DEFAULT_SLOW_BATCH_DURATION);
    assert_eq!(cfg.slow_batch_threshold, DEFAULT_SLOW_BATCH_THRESHOLD);
    assert!(cfg.max_single_batch_duration <= Duration::from_secs(3));
    assert!(cfg.slow_batch_duration <= Duration::from_secs(1));
}

#[test]
fn backfill_guard_trips_on_single_slow_batch_and_sliding_window() {
    let mut guard = BackfillGuard::conservative();
    let t0 = Instant::now();

    assert_eq!(
        guard.record_batch_at(t0, Duration::from_millis(120), 200),
        BackfillGuardDecision::Continue
    );
    assert!(matches!(
        guard.record_batch_at(t0 + Duration::from_secs(1), Duration::from_millis(900), 200),
        BackfillGuardDecision::SlowDown {
            slow_batches_in_window: 1,
            ..
        }
    ));
    // 窗口外旧慢批过期后重新计数。
    assert!(matches!(
        guard.record_batch_at(
            t0 + Duration::from_secs(70),
            Duration::from_millis(950),
            200
        ),
        BackfillGuardDecision::SlowDown {
            slow_batches_in_window: 1,
            ..
        }
    ));
    assert!(matches!(
        guard.record_batch_at(
            t0 + Duration::from_secs(80),
            Duration::from_millis(950),
            200
        ),
        BackfillGuardDecision::SlowDown {
            slow_batches_in_window: 2,
            ..
        }
    ));
    assert!(matches!(
        guard.record_batch_at(
            t0 + Duration::from_secs(90),
            Duration::from_millis(950),
            200
        ),
        BackfillGuardDecision::TripCircuit {
            slow_batches_in_window: 3,
            ..
        }
    ));
    assert!(guard.is_tripped());
    assert_eq!(guard.metrics().total_batches, 5);
    assert_eq!(guard.metrics().total_rows, 1_000);
    assert!(guard.metrics().avg_batch_ms() > 0);
}

#[test]
fn concurrent_backfill_guard_is_sticky_after_single_batch_trip() {
    let guard = SharedBackfillGuard::conservative();
    let t0 = Instant::now();
    let tripped = guard.record_batch_at(t0, Duration::from_millis(3_001), 100);
    assert!(matches!(tripped, BackfillGuardDecision::TripCircuit { .. }));
    assert!(guard.is_tripped());
    let follow_up =
        guard.record_batch_at(t0 + Duration::from_secs(1), Duration::from_millis(5), 100);
    assert!(matches!(
        follow_up,
        BackfillGuardDecision::TripCircuit { .. }
    ));
}

#[tokio::test]
async fn query_in_chunks_and_prune_in_batches_enforce_bounds_and_limits() {
    let keys: Vec<i64> = (1..=11).collect();
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_ref = Arc::clone(&calls);
    let out = query_in_chunks(&keys, 4, move |chunk| {
        let calls = Arc::clone(&calls_ref);
        let vals = chunk.to_vec();
        async move {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(vals.into_iter().map(|v| v * 10).collect())
        }
    })
    .await
    .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    assert_eq!(out.len(), 11);
    assert!(
        query_in_chunks::<i64, i64, _, _>(&[], 4, |_| async { Ok(vec![1]) })
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        query_in_chunks::<i64, i64, _, _>(&keys, 0, |_| async { Ok(vec![]) })
            .await
            .is_err()
    );

    let remaining = Arc::new(AtomicUsize::new(12));
    let rem_ref = Arc::clone(&remaining);
    let report = prune_in_batches(
        PruneOptions::default()
            .with_batch_size(5)
            .with_pause(Duration::ZERO),
        move |limit| {
            let rem = Arc::clone(&rem_ref);
            async move {
                let left = rem.load(Ordering::SeqCst);
                let take = left.min(limit as usize);
                rem.fetch_sub(take, Ordering::SeqCst);
                Ok(take as u64)
            }
        },
    )
    .await
    .unwrap();
    assert_eq!(report.deleted_rows, 12);
    assert_eq!(report.batches, 3);
    assert!(!report.stopped_by_limit);
    assert!(report.tripped_reason.is_none());

    let capped = prune_in_batches(
        PruneOptions::default()
            .with_batch_size(5)
            .with_max_batches(2)
            .with_pause(Duration::ZERO),
        |limit| async move { Ok(limit) },
    )
    .await
    .unwrap();
    assert_eq!(capped.batches, 2);
    assert_eq!(capped.deleted_rows, 10);
    assert!(capped.stopped_by_limit);
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn sqlite_insert_many_chunked_query_and_prune_round_trip() {
    use sea_orm::{ColumnTrait, ConnectionTrait, Database, QueryFilter};

    let db = Database::connect("sqlite::memory:").await.unwrap();
    db.execute_unprepared(
        "CREATE TABLE e4_batch_items (id BIGINT PRIMARY KEY, label TEXT NOT NULL)",
    )
    .await
    .unwrap();

    let models: Vec<item::ActiveModel> = (1..=25)
        .map(|id| item::ActiveModel {
            id: Set(id),
            label: Set(format!("row-{id}")),
        })
        .collect();
    let inserted = insert_many_chunked(&db, models, 7).await.unwrap();
    assert_eq!(inserted, 25);
    assert_eq!(
        insert_many_chunked(&db, std::iter::empty::<item::ActiveModel>(), 7)
            .await
            .unwrap(),
        0
    );
    assert!(
        insert_many_chunked(&db, std::iter::empty::<item::ActiveModel>(), 0)
            .await
            .is_err()
    );

    let ids: Vec<i64> = (1..=25).collect();
    let fetched = query_in_chunks(&ids, 6, |chunk| {
        let db = db.clone();
        let chunk = chunk.to_vec();
        async move {
            item::Entity::find()
                .filter(item::Column::Id.is_in(chunk))
                .all(&db)
                .await
        }
    })
    .await
    .unwrap();
    assert_eq!(fetched.len(), 25);

    let report = prune_in_batches(
        PruneOptions::default()
            .with_batch_size(8)
            .with_pause(Duration::ZERO),
        |limit| {
            let db = db.clone();
            async move {
                let res = db
                    .execute_unprepared(&format!(
                        "DELETE FROM e4_batch_items WHERE id IN (SELECT id FROM e4_batch_items ORDER BY id LIMIT {limit})"
                    ))
                    .await?;
                Ok(res.rows_affected())
            }
        },
    )
    .await
    .unwrap();
    assert_eq!(report.deleted_rows, 25);
    assert_eq!(report.batches, 4);
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn sqlite_insert_many_chunked_counts_actual_inserted_rows_and_preserves_tx_boundaries() {
    use sea_orm::{ConnectionTrait, Database, PaginatorTrait, TransactionTrait};

    let make_rows = |ids: &[i64]| -> Vec<item::ActiveModel> {
        ids.iter()
            .map(|id| item::ActiveModel {
                id: Set(*id),
                label: Set(format!("row-{id}")),
            })
            .collect()
    };

    // ON CONFLICT IGNORE：单批重复 ID 只计实际插入行
    let ignore_db = Database::connect("sqlite::memory:").await.unwrap();
    ignore_db
        .execute_unprepared(
            "CREATE TABLE e4_batch_items (id BIGINT PRIMARY KEY ON CONFLICT IGNORE, label TEXT NOT NULL)",
        )
        .await
        .unwrap();
    let inserted_dup = insert_many_chunked(&ignore_db, make_rows(&[1, 1]), 2)
        .await
        .unwrap();
    assert_eq!(inserted_dup, 1);
    assert_eq!(item::Entity::find().count(&ignore_db).await.unwrap(), 1);

    // 跨批混合重复与新行不漏不重（批次 [1, 2] -> 1, [3, 2] -> 1, [4, 4] -> 1, [1] -> 0）
    let inserted_cross = insert_many_chunked(&ignore_db, make_rows(&[1, 2, 3, 2, 4, 4, 1]), 2)
        .await
        .unwrap();
    assert_eq!(inserted_cross, 3);
    assert_eq!(item::Entity::find().count(&ignore_db).await.unwrap(), 4);

    // 空集合返回 0
    let inserted_empty =
        insert_many_chunked(&ignore_db, std::iter::empty::<item::ActiveModel>(), 2)
            .await
            .unwrap();
    assert_eq!(inserted_empty, 0);
    assert_eq!(item::Entity::find().count(&ignore_db).await.unwrap(), 4);

    // 普通主键表：不同 ID 返回 2
    let normal_db = Database::connect("sqlite::memory:").await.unwrap();
    normal_db
        .execute_unprepared(
            "CREATE TABLE e4_batch_items (id BIGINT PRIMARY KEY, label TEXT NOT NULL)",
        )
        .await
        .unwrap();
    let inserted_normal = insert_many_chunked(&normal_db, make_rows(&[1, 2]), 2)
        .await
        .unwrap();
    assert_eq!(inserted_normal, 2);
    assert_eq!(item::Entity::find().count(&normal_db).await.unwrap(), 2);

    // 跨批冲突直连保留首批并上抛写入错误
    let partial_db = Database::connect("sqlite::memory:").await.unwrap();
    partial_db
        .execute_unprepared(
            "CREATE TABLE e4_batch_items (id BIGINT PRIMARY KEY, label TEXT NOT NULL)",
        )
        .await
        .unwrap();
    assert!(
        insert_many_chunked(&partial_db, make_rows(&[1, 2, 1]), 2)
            .await
            .is_err()
    );
    assert_eq!(item::Entity::find().count(&partial_db).await.unwrap(), 2);

    // 显式事务中失败由调用方回滚，保留调用方事务边界
    let tx_db = Database::connect("sqlite::memory:").await.unwrap();
    tx_db
        .execute_unprepared(
            "CREATE TABLE e4_batch_items (id BIGINT PRIMARY KEY, label TEXT NOT NULL)",
        )
        .await
        .unwrap();
    let tx = tx_db.begin().await.unwrap();
    assert!(
        insert_many_chunked(&tx, make_rows(&[1, 2, 1]), 2)
            .await
            .is_err()
    );
    tx.rollback().await.unwrap();
    assert_eq!(item::Entity::find().count(&tx_db).await.unwrap(), 0);
}

#[cfg(feature = "seaorm-mysql")]
#[tokio::test]
#[ignore = "需要设置 KXED_TEST_SEAORM_DATABASE_URL 指向真实 TiDB/MySQL 实例"]
async fn tidb_batch_insert_query_and_prune_end_to_end() {
    use sea_orm::{ColumnTrait, ConnectionTrait, Database, QueryFilter};

    let url = std::env::var("KXED_TEST_SEAORM_DATABASE_URL")
        .expect("set KXED_TEST_SEAORM_DATABASE_URL to TiDB/MySQL");
    let db = Database::connect(&url).await.expect("connect TiDB");
    db.execute_unprepared("DROP TABLE IF EXISTS `e4_batch_items`")
        .await
        .unwrap();
    db.execute_unprepared(
        "CREATE TABLE `e4_batch_items` (id BIGINT PRIMARY KEY, label VARCHAR(64) NOT NULL)",
    )
    .await
    .unwrap();

    let models: Vec<item::ActiveModel> = (1..=55)
        .map(|id| item::ActiveModel {
            id: Set(id),
            label: Set(format!("tidb-{id}")),
        })
        .collect();
    let inserted = insert_many_chunked(&db, models, 20).await.unwrap();
    assert_eq!(inserted, 55);

    let ids: Vec<i64> = (1..=55).collect();
    let fetched = query_in_chunks(&ids, 15, |chunk| {
        let db = db.clone();
        let chunk = chunk.to_vec();
        async move {
            item::Entity::find()
                .filter(item::Column::Id.is_in(chunk))
                .all(&db)
                .await
        }
    })
    .await
    .unwrap();
    assert_eq!(fetched.len(), 55);

    let report = prune_in_batches(
        PruneOptions::default()
            .with_batch_size(20)
            .with_pause(Duration::ZERO),
        |limit| {
            let db = db.clone();
            async move {
                let res = db
                    .execute_unprepared(&format!(
                        "DELETE FROM `e4_batch_items` ORDER BY id LIMIT {limit}"
                    ))
                    .await?;
                Ok(res.rows_affected())
            }
        },
    )
    .await
    .unwrap();
    assert_eq!(report.deleted_rows, 55);
    assert_eq!(report.batches, 3);
    assert!(report.tripped_reason.is_none());

    db.execute_unprepared("DROP TABLE IF EXISTS `e4_batch_items`")
        .await
        .unwrap();
}
