use crate::support::{until, until_async};
use crate::sync::engine::{BatchFault, FaultEngine};
use crate::sync::support::{settings, Fixture, Item};
use kxed_core::plugin::PluginStopSignal;
use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, Statement};
use kxed_plugins::search::sync::{SyncRelay, SyncSettings, OUTBOX_TABLE};
use kxed_plugins::search::Searchable;
use std::sync::Arc;
use std::time::{Duration, Instant};

const LEASE: Duration = Duration::from_millis(1_000);

fn short() -> SyncSettings {
    SyncSettings {
        lease: LEASE,
        ..settings()
    }
}

async fn attempts(fixture: &Fixture) -> Vec<i32> {
    let backend = fixture.db.get_database_backend();
    let sql = format!("SELECT attempts FROM {OUTBOX_TABLE} ORDER BY id");
    let rows = fixture
        .db
        .query_all_raw(Statement::from_string(backend, sql))
        .await
        .unwrap();
    rows.iter()
        .map(|row| row.try_get_by_index::<i32>(0).unwrap())
        .collect()
}

/// 租约按 outbox 记录的到期时刻失效，接手者轮询领取，不用本机 sleep 等租期。
async fn taken_after_the_lease(fixture: &Fixture, rescuer: &SyncRelay<FaultEngine>, keys: &[&str]) {
    until_async("the rescuer to write every row", async || {
        rescuer.run_once().await.unwrap();
        fixture.keys().await == keys
    })
    .await;
    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!((status.pending, status.dead_letters), (0, 0));
}

async fn hung_in_engine(fixture: &Fixture) {
    until("the write to enter the hanging engine", || {
        fixture.engine.entered_hangs() == 1
    })
    .await;
}

/// 没有外部版本的引擎上，stop 宽限到期时仍在途的写入可能晚于接手者生效：这批行不交还、不退还尝试次数，租约到期后再被重领。
pub async fn an_unversioned_write_in_flight_keeps_its_lease_through_stop(fixture: &Fixture) {
    fixture.engine.without_external_versions();
    fixture.engine.fail_batches(BatchFault::Hang, 1);
    fixture.insert(1, "one").await;
    let relay = Arc::new(SyncRelay::new(
        fixture.handle(short()),
        fixture.registry.clone(),
    ));
    let (signal, stop) = PluginStopSignal::new();
    let task = tokio::spawn(relay.clone().run(stop));
    hung_in_engine(fixture).await;
    let now = Instant::now();
    relay.stop_by(
        now + Duration::from_millis(100),
        now + Duration::from_secs(1),
    );
    signal.cancel();
    tokio::time::timeout(crate::support::EVENT_LIMIT, task)
        .await
        .expect("stop is bounded by the grace")
        .unwrap()
        .unwrap();
    assert_eq!(attempts(fixture).await, [1]);
    assert_eq!(fixture.held_by(relay.owner()).await, [true]);
    let rescuer = SyncRelay::new(fixture.handle(short()), fixture.registry.clone());
    taken_after_the_lease(fixture, &rescuer, &["1"]).await;
}

/// 手动推进的一轮在没有外部版本的引擎写入中途被调用方丢弃：在途的行同样保持租约，不在后台交还。
/// 同一轮还没发出的第二行由后台交还退还，它的 attempts 归零即后台交还已经执行。
pub async fn an_unversioned_write_in_flight_survives_a_cancelled_manual_round(fixture: &Fixture) {
    fixture.engine.without_external_versions();
    fixture.engine.limit_batch_docs(1);
    fixture.engine.fail_batches(BatchFault::Hang, 1);
    fixture.insert(1, "one").await;
    fixture.insert(2, "two").await;
    let relay = SyncRelay::new(fixture.handle(short()), fixture.registry.clone());
    tokio::select! {
        _ = relay.run_once() => panic!("the round hangs in the engine"),
        () = hung_in_engine(fixture) => {}
    }
    // 后台交还的期限按合同绑定为四分之一租约，没有单独放宽它的公开参数；在途的行又要等满租约才被接手。
    until_async("the unsent row to be surrendered", async || {
        attempts(fixture).await == [1, 0]
    })
    .await;
    assert_eq!(fixture.held_by(relay.owner()).await, [true, false]);
    let rescuer = SyncRelay::new(fixture.handle(short()), fixture.registry.clone());
    taken_after_the_lease(fixture, &rescuer, &["1", "2"]).await;
}
