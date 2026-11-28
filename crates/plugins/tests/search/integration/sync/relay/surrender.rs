use super::{hung_in_engine, take_over};
use crate::support::{until_async, EVENT_LIMIT};
use crate::sync::engine::BatchFault;
use crate::sync::support::{settings, Fixture};
use kxed_core::plugin::PluginStopSignal;
use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, Statement, TransactionTrait};
use kxed_plugins::search::sync::{SyncRelay, SyncSettings, OUTBOX_TABLE, PROGRESS_TABLE};
use kxed_plugins::search::SearchError;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 领取后遇到数据库错误的一轮立即交还本轮行并退还尝试次数，恢复后立即可重新领取。
pub async fn a_database_error_round_refunds_its_claim(fixture: &Fixture) {
    fixture.insert(1, "one").await;
    let backend = fixture.db.get_database_backend();
    let rename = |from: &str, to: &str| {
        Statement::from_string(backend, format!("ALTER TABLE {from} RENAME TO {to}"))
    };
    let hidden = format!("{PROGRESS_TABLE}_hidden");
    fixture
        .db
        .execute_raw(rename(PROGRESS_TABLE, &hidden))
        .await
        .unwrap();
    let relay = fixture.relay();
    for _ in 0..3 {
        relay.run_once().await.unwrap_err();
    }
    assert_eq!(fixture.attempts().await, [0]);

    fixture
        .db
        .execute_raw(rename(&hidden, PROGRESS_TABLE))
        .await
        .unwrap();
    let taken = relay.run_once().await.unwrap();
    assert_eq!((taken.claimed, taken.applied), (1, 1));
    assert_eq!(fixture.keys().await, ["1"]);
}

/// 手动推进轮次在引擎调用期间被取消时立即交还本轮租约并退还尝试次数。
pub async fn a_cancelled_manual_round_surrenders_its_claim(fixture: &Fixture) {
    fixture.engine.fail_batches(BatchFault::Hang, 1);
    fixture.insert(1, "one").await;
    let relay = fixture.relay();
    tokio::select! {
        _ = relay.run_once() => panic!("the round hangs in the engine"),
        () = hung_in_engine(fixture) => {}
    }

    until_async("the claim to be surrendered", async || {
        fixture.attempts().await == [0]
    })
    .await;
    let rescuer = fixture.relay();
    let taken = rescuer.run_once().await.unwrap();
    assert_eq!((taken.claimed, taken.applied), (1, 1));
    assert_eq!(fixture.keys().await, ["1"]);
}

/// `stop_by` 触发后手动推进直接拒绝领取，避免退出前产生新的占用租约。
pub async fn a_stopping_relay_refuses_manual_rounds(fixture: &Fixture) {
    fixture.insert(1, "one").await;
    let relay = fixture.relay();
    let now = Instant::now();
    relay.stop_by(now, now);
    assert_eq!(relay.run_once().await, Err(SearchError::Unavailable));
    assert_eq!(
        relay.drain_for(Duration::from_secs(1)).await,
        Err(SearchError::Unavailable)
    );
    assert_eq!(fixture.attempts().await, [0]);

    let taken = fixture.relay().run_once().await.unwrap();
    assert_eq!((taken.claimed, taken.applied), (1, 1));
}

/// 停止交还租约受 `release` 期限约束：outbox 被并发事务锁住时 `run` 按期返回，剩余记录待租约到期后接手。
pub async fn surrender_is_bounded_by_the_release_deadline(fixture: &Fixture) {
    let short = SyncSettings {
        lease: Duration::from_millis(1_500),
        ..settings()
    };
    fixture.engine.fail_batches(BatchFault::Hang, 1);
    fixture.insert(1, "one").await;
    let relay = Arc::new(SyncRelay::new(
        fixture.handle(short),
        fixture.registry.clone(),
    ));
    let (signal, stop) = PluginStopSignal::new();
    let task = tokio::spawn(relay.clone().run(stop));
    hung_in_engine(fixture).await;

    let blocker = fixture.db.begin().await.unwrap();
    let lock = format!("UPDATE {OUTBOX_TABLE} SET attempts = attempts");
    blocker
        .execute_raw(Statement::from_string(
            fixture.db.get_database_backend(),
            lock,
        ))
        .await
        .unwrap();
    let now = Instant::now();
    relay.stop_by(
        now + Duration::from_millis(50),
        now + Duration::from_millis(300),
    );
    signal.cancel();
    tokio::time::timeout(EVENT_LIMIT, task)
        .await
        .expect("surrender is bounded by the release deadline")
        .unwrap()
        .unwrap();
    blocker.rollback().await.unwrap();

    let rescuer = SyncRelay::new(fixture.handle(short), fixture.registry.clone());
    let taken = take_over(&rescuer).await;
    assert_eq!(taken.applied, 1);
    assert_eq!(fixture.keys().await, ["1"]);
}
