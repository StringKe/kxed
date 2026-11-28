mod surrender;
pub use surrender::*;

use crate::support::{until, until_async, EVENT_LIMIT};
use crate::sync::engine::{BatchFault, FaultEngine};
use crate::sync::support::{item, settings, Fixture, Item};
use kxed_core::plugin::PluginStopSignal;
use kxed_core::testing::UNTESTED_LEASE;
use kxed_plugins::seaorm::sea_orm::{ActiveModelTrait, ActiveValue::Set, TransactionTrait};
use kxed_plugins::search::sync::{RelayReport, SyncRelay, SyncSettings};
use kxed_plugins::search::Searchable;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

const ROWS: i64 = 60;

pub async fn insert_many(fixture: &Fixture, rows: i64) {
    let transaction = fixture.db.begin().await.unwrap();
    let mut keys = Vec::new();
    for id in 1..=rows {
        item::ActiveModel {
            id: Set(id),
            title: Set(format!("item {id}")),
            hidden: Set(false),
        }
        .insert(&transaction)
        .await
        .unwrap();
        keys.push(id.to_string());
    }
    fixture
        .search
        .record_changes(&transaction, Item::INDEX, &keys)
        .await
        .unwrap();
    transaction.commit().await.unwrap();
}

/// 同一数据库上的两个 relay 并发排空：租约保证每行仅被单个 relay 处理。
pub async fn concurrent_relays_process_each_row_once(fixture: &Fixture) {
    insert_many(fixture, ROWS).await;
    let small = SyncSettings {
        batch_size: 7,
        ..settings()
    };
    let first = SyncRelay::new(fixture.handle(small), fixture.registry.clone());
    let second = SyncRelay::new(fixture.handle(small), fixture.registry.clone());
    assert_ne!(first.owner(), second.owner());
    let timeout = Duration::from_secs(30);
    let (left, right) = tokio::join!(first.drain_for(timeout), second.drain_for(timeout));
    let (left, right) = (left.unwrap(), right.unwrap());
    assert_eq!(left.claimed + right.claimed, ROWS as u64);
    assert_eq!(left.applied + right.applied, ROWS as u64);

    let mut per_key: HashMap<String, usize> = HashMap::new();
    for write in fixture.engine.writes() {
        *per_key.entry(write.key).or_default() += 1;
    }
    assert_eq!(per_key.len(), ROWS as usize);
    assert!(per_key.values().all(|count| *count == 1), "{per_key:?}");
    assert_eq!(
        fixture
            .search
            .sync_status(Item::INDEX)
            .await
            .unwrap()
            .pending,
        0
    );
}

/// 持租约的 relay 阻塞在引擎调用中时：租约有效期内不被抢占，到期后由其他实例接手。
pub async fn expired_leases_are_taken_over(fixture: &Fixture) {
    let short = SyncSettings {
        lease: Duration::from_millis(400),
        ..settings()
    };
    fixture.engine.fail_batches(BatchFault::Hang, 1);
    fixture.insert(1, "one").await;

    let stuck = Arc::new(SyncRelay::new(
        fixture.handle(short),
        fixture.registry.clone(),
    ));
    let task = tokio::spawn({
        let stuck = stuck.clone();
        async move { stuck.run_once().await }
    });
    hung_in_engine(fixture).await;

    let rescuer = SyncRelay::new(fixture.handle(short), fixture.registry.clone());
    let early = rescuer.run_once().await.unwrap();
    assert_eq!(early.claimed, 0, "the lease is still held");

    let taken = take_over(&rescuer).await;
    assert_eq!((taken.claimed, taken.applied), (1, 1));
    assert_eq!(fixture.keys().await, ["1"]);
    assert_eq!(
        fixture
            .search
            .sync_status(Item::INDEX)
            .await
            .unwrap()
            .pending,
        0
    );
    task.abort();
}

/// 托管循环在引擎调用阻塞期间收到停止信号：宽限期届满放弃当前轮次、交还租约并退还尝试次数。
pub async fn stopped_relay_surrenders_its_round(fixture: &Fixture) {
    fixture.engine.fail_batches(BatchFault::Hang, 1);
    fixture.insert(1, "one").await;

    let relay = Arc::new(fixture.relay());
    let (signal, stop) = PluginStopSignal::new();
    let task = tokio::spawn(relay.clone().run(stop));
    hung_in_engine(fixture).await;
    assert!(!task.is_finished());
    let rescuer = fixture.relay();
    let early = rescuer.run_once().await.unwrap();
    assert_eq!(early.claimed, 0, "the round holds the lease");
    assert_eq!(fixture.attempts().await, [1]);

    let now = Instant::now();
    relay.stop_by(
        now + Duration::from_millis(100),
        now + Duration::from_secs(1),
    );
    signal.cancel();
    let stopped = tokio::time::timeout(EVENT_LIMIT, task).await;
    stopped
        .expect("stop is bounded by the grace")
        .unwrap()
        .unwrap();
    assert_eq!(fixture.attempts().await, [0]);

    let taken = rescuer.run_once().await.unwrap();
    assert_eq!((taken.claimed, taken.applied), (1, 1));
    assert_eq!(fixture.keys().await, ["1"]);
    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!((status.pending, status.dead_letters), (0, 0));
}

/// 引擎写入挂起时在四分之三租约截止时刻放弃该批并返回，保留租约至到期后由其他实例接手。
pub async fn a_hung_engine_write_is_abandoned_at_the_round_deadline(fixture: &Fixture) {
    let short = SyncSettings {
        lease: Duration::from_secs(2),
        ..settings()
    };
    fixture.engine.fail_batches(BatchFault::Hang, 1);
    fixture.insert(1, "one").await;
    let relay = SyncRelay::new(fixture.handle(short), fixture.registry.clone());
    let report = tokio::time::timeout(EVENT_LIMIT, relay.run_once())
        .await
        .expect("the write is bounded by the round deadline")
        .unwrap();
    assert_eq!(
        (report.claimed, report.abandoned, report.applied),
        (1, 1, 0)
    );
    assert_eq!(fixture.attempts().await, [1]);
    assert_eq!(fixture.held_by(relay.owner()).await, [true]);
    let rescuer = SyncRelay::new(fixture.handle(short), fixture.registry.clone());
    let taken = take_over(&rescuer).await;
    assert_eq!((taken.claimed, taken.applied), (1, 1));
    assert_eq!(fixture.keys().await, ["1"]);
}

/// 请求已发出并超过本轮截止时刻的记录在停止时保留租约，防止无外部版本的在途写入覆盖接手方写入。
pub async fn a_timed_out_write_keeps_its_lease_through_stop(fixture: &Fixture) {
    let short = SyncSettings {
        lease: Duration::from_millis(2_000),
        ..settings()
    };
    let idle = SyncSettings {
        poll_interval: UNTESTED_LEASE,
        max_backoff: UNTESTED_LEASE,
        ..short
    };
    fixture.engine.fail_batches(BatchFault::Hang, 1);
    fixture.insert(1, "one").await;
    let relay = Arc::new(SyncRelay::new(
        fixture.handle(idle),
        fixture.registry.clone(),
    ));
    let (signal, stop) = PluginStopSignal::new();
    let task = tokio::spawn(relay.clone().run(stop));
    until("the round deadline to abandon the hung write", || {
        fixture.engine.abandoned_hangs() == 1
    })
    .await;
    let now = Instant::now();
    relay.stop_by(
        now + Duration::from_millis(100),
        now + Duration::from_secs(1),
    );
    signal.cancel();
    tokio::time::timeout(EVENT_LIMIT, task)
        .await
        .expect("stop is bounded by the grace")
        .unwrap()
        .unwrap();
    assert_eq!(fixture.attempts().await, [1]);
    assert_eq!(fixture.held_by(relay.owner()).await, [true]);
    let rescuer = SyncRelay::new(fixture.handle(short), fixture.registry.clone());
    let taken = take_over(&rescuer).await;
    assert_eq!((taken.claimed, taken.applied), (1, 1));
    assert_eq!(fixture.keys().await, ["1"]);
}

pub(super) async fn take_over(rescuer: &SyncRelay<FaultEngine>) -> RelayReport {
    let mut taken = RelayReport::default();
    until_async("the rescuer to take the row over", async || {
        taken = rescuer.run_once().await.unwrap();
        taken.claimed > 0
    })
    .await;
    taken
}

pub(super) async fn hung_in_engine(fixture: &Fixture) {
    until("the relay write to hang in the engine", || {
        fixture.engine.entered_hangs() == 1
    })
    .await;
}
