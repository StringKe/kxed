use crate::engine::{BatchFault, KeyFault};
use crate::fixture::{settings, Fixture, Item};
use kxed_plugin_seaorm::sea_orm::{ConnectionTrait, Statement, TransactionTrait};
use kxed_plugin_search::sync::{SyncRelay, SyncSettings, OUTBOX_TABLE};
use kxed_plugin_search::{SearchError, Searchable};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 结算晚于租约被接手：仍由本令牌持有的行删除 0 行，不为它写 dead letter，行留给接手者处理。
pub async fn a_taken_over_lease_settles_no_dead_letter(fixture: &Fixture) {
    fixture.engine.fail_key("1", KeyFault::Failed, 1);
    fixture.engine.fail_batches(BatchFault::Pause, 1);
    fixture.insert(1, "one").await;
    let relay = Arc::new(fixture.relay());
    let round = tokio::spawn({
        let relay = relay.clone();
        async move { relay.run_once().await }
    });
    fixture.engine.paused().await;
    let takeover = format!("UPDATE {OUTBOX_TABLE} SET lease_owner = 'another relay'");
    fixture
        .db
        .execute_raw(Statement::from_string(
            fixture.db.get_database_backend(),
            takeover,
        ))
        .await
        .unwrap();
    fixture.engine.resume();
    round.await.unwrap().unwrap();

    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!((status.pending, status.dead_letters), (1, 0));
}

/// 数据库语句卡在锁上时一轮以租约为界返回并交还租约，锁释放后照常投递。
pub async fn a_blocked_claim_is_bounded_by_the_lease(fixture: &Fixture) {
    let short = SyncSettings {
        lease: Duration::from_secs(1),
        ..settings()
    };
    fixture.insert(1, "one").await;
    let blocker = fixture.db.begin().await.unwrap();
    let lock = format!("UPDATE {OUTBOX_TABLE} SET attempts = attempts");
    blocker
        .execute_raw(Statement::from_string(
            fixture.db.get_database_backend(),
            lock,
        ))
        .await
        .unwrap();
    let relay = SyncRelay::new(fixture.handle(short), fixture.registry.clone());
    let started = Instant::now();
    let result = tokio::time::timeout(Duration::from_secs(4), relay.run_once())
        .await
        .expect("the round is bounded by its lease");
    assert_eq!(result, Err(SearchError::Unavailable));
    assert!(started.elapsed() < Duration::from_secs(3));
    blocker.rollback().await.unwrap();

    tokio::time::sleep(Duration::from_millis(1_100)).await;
    let taken = relay.drain(Duration::from_secs(5)).await.unwrap();
    assert_eq!(taken.applied, 1);
    assert_eq!(fixture.keys().await, ["1"]);
}
