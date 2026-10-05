use crate::sync::engine::{BatchFault, FaultEngine};
use crate::sync::fixture::{item, settings, Fixture, Item};
use kxed_core::plugin::PluginStopSignal;
use kxed_plugin_seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ConnectionTrait, Statement, TransactionTrait,
};
use kxed_plugin_search::sync::{SyncRelay, SyncSettings, OUTBOX_TABLE, PROGRESS_TABLE};
use kxed_plugin_search::{SearchError, Searchable};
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

/// 同一数据库上的两个 relay 同时排空：租约让每一行只被一个 relay 处理。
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
    let (left, right) = tokio::join!(first.drain(timeout), second.drain(timeout));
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

/// 持有租约的 relay 卡死在引擎调用里（等同 SIGSTOP 或崩溃）：租约期内别人领不到，过期后被接手。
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
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(!task.is_finished());

    let rescuer = SyncRelay::new(fixture.handle(short), fixture.registry.clone());
    let early = rescuer.run_once().await.unwrap();
    assert_eq!(early.claimed, 0, "the lease is still held");

    tokio::time::sleep(Duration::from_millis(400)).await;
    let taken = rescuer.run_once().await.unwrap();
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

/// 托管循环在一轮卡在引擎调用时收到 stop：宽限期过后放弃这一轮，交还租约并退还尝试次数，
/// 其他 relay 无需等待租约到期即可领取。
pub async fn stopped_relay_surrenders_its_round(fixture: &Fixture) {
    fixture.engine.fail_batches(BatchFault::Hang, 1);
    fixture.insert(1, "one").await;

    let relay = Arc::new(fixture.relay());
    let (signal, stop) = PluginStopSignal::new();
    let task = tokio::spawn(relay.clone().run(stop));
    tokio::time::sleep(Duration::from_millis(150)).await;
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
    let stopped = tokio::time::timeout(Duration::from_secs(2), task).await;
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

/// 引擎写入卡住时一轮在四分之三租约处放弃这一批并返回，行保持租约，到期后被接手者写入。
pub async fn a_hung_engine_write_is_abandoned_at_the_round_deadline(fixture: &Fixture) {
    let short = SyncSettings {
        lease: Duration::from_secs(2),
        ..settings()
    };
    fixture.engine.fail_batches(BatchFault::Hang, 1);
    fixture.insert(1, "one").await;
    let relay = SyncRelay::new(fixture.handle(short), fixture.registry.clone());
    let report = tokio::time::timeout(Duration::from_secs(5), relay.run_once())
        .await
        .expect("the write is bounded by the round deadline")
        .unwrap();
    assert_eq!(
        (report.claimed, report.abandoned, report.applied),
        (1, 1, 0)
    );
    assert_eq!(fixture.attempts().await, [1]);
    // 放弃发生在租约到期之前：此刻接手者还领不到这一行，不用本机计时比较租期。
    let rescuer = SyncRelay::new(fixture.handle(short), fixture.registry.clone());
    assert_eq!(rescuer.run_once().await.unwrap().claimed, 0);
    let taken = take_over(&rescuer).await;
    assert_eq!((taken.claimed, taken.applied), (1, 1));
    assert_eq!(fixture.keys().await, ["1"]);
}

/// 请求已发出但超过本轮截止时间的行在停止时不交还：不带外部版本的引擎上在途的旧写入
/// 可能覆盖接手者的新写入，这些行保持租约到期后再被重领。
pub async fn a_timed_out_write_keeps_its_lease_through_stop(fixture: &Fixture) {
    let short = SyncSettings {
        lease: Duration::from_millis(2_000),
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
    tokio::time::sleep(Duration::from_millis(1_600)).await;
    let now = Instant::now();
    relay.stop_by(
        now + Duration::from_millis(100),
        now + Duration::from_secs(1),
    );
    signal.cancel();
    tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .expect("stop is bounded by the grace")
        .unwrap()
        .unwrap();
    assert_eq!(fixture.attempts().await, [1]);
    let rescuer = SyncRelay::new(fixture.handle(short), fixture.registry.clone());
    assert_eq!(rescuer.run_once().await.unwrap().claimed, 0);
    let taken = take_over(&rescuer).await;
    assert_eq!((taken.claimed, taken.applied), (1, 1));
    assert_eq!(fixture.keys().await, ["1"]);
}

/// 租约按数据库时钟到期，接手者轮询领取，不用本机 sleep 等租期。
async fn take_over(rescuer: &SyncRelay<FaultEngine>) -> kxed_plugin_search::sync::RelayReport {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let taken = rescuer.run_once().await.unwrap();
            if taken.claimed > 0 {
                return taken;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the rescuer takes the row over once its lease expires")
}

/// 领取之后数据库出错的一轮立即交还本轮行并退还尝试次数：反复抖动不会把正常变更推向 dead letter，
/// 恢复后不必等租约到期即可写入。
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

/// 手动推进的一轮卡在引擎调用时被调用方丢弃（HTTP 取消、Task drain 到期）：本轮租约立即交还、
/// 尝试次数退还，其他 relay 无需等租约到期。
pub async fn a_cancelled_manual_round_surrenders_its_claim(fixture: &Fixture) {
    fixture.engine.fail_batches(BatchFault::Hang, 1);
    fixture.insert(1, "one").await;
    let relay = fixture.relay();
    let cancelled = tokio::time::timeout(Duration::from_millis(150), relay.run_once()).await;
    assert!(cancelled.is_err(), "the round hangs in the engine");

    let deadline = Instant::now() + Duration::from_secs(2);
    while fixture.attempts().await != [0] {
        assert!(Instant::now() < deadline, "the claim was not surrendered");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let rescuer = fixture.relay();
    let taken = rescuer.run_once().await.unwrap();
    assert_eq!((taken.claimed, taken.applied), (1, 1));
    assert_eq!(fixture.keys().await, ["1"]);
}

/// `stop_by` 之后手动推进不再领取：托管循环已交还租约，新领取的行不会在退出后停滞一个租约。
pub async fn a_stopping_relay_refuses_manual_rounds(fixture: &Fixture) {
    fixture.insert(1, "one").await;
    let relay = fixture.relay();
    let now = Instant::now();
    relay.stop_by(now, now);
    assert_eq!(relay.run_once().await, Err(SearchError::Unavailable));
    assert_eq!(
        relay.drain(Duration::from_secs(1)).await,
        Err(SearchError::Unavailable)
    );
    assert_eq!(fixture.attempts().await, [0]);

    let taken = fixture.relay().run_once().await.unwrap();
    assert_eq!((taken.claimed, taken.applied), (1, 1));
}

/// 停止时交还租约受 `release` 期限约束：outbox 被另一个事务锁住时 `run` 仍按期返回，
/// 行最迟在租约到期后被重领。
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
    tokio::time::sleep(Duration::from_millis(150)).await;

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
    tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .expect("surrender is bounded by the release deadline")
        .unwrap()
        .unwrap();
    blocker.rollback().await.unwrap();

    tokio::time::sleep(Duration::from_millis(1_500)).await;
    let rescuer = SyncRelay::new(fixture.handle(short), fixture.registry.clone());
    let taken = rescuer.drain(Duration::from_secs(5)).await.unwrap();
    assert_eq!(taken.applied, 1);
    assert_eq!(fixture.keys().await, ["1"]);
}
