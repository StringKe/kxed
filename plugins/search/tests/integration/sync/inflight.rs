use crate::sync::engine::{BatchFault, FaultEngine};
use crate::sync::support::{settings, Fixture, Item};
use kxed_core::plugin::PluginStopSignal;
use kxed_plugin_seaorm::sea_orm::{ConnectionTrait, Statement};
use kxed_plugin_search::sync::{SyncRelay, SyncSettings, OUTBOX_TABLE};
use kxed_plugin_search::Searchable;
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

async fn taken_after_the_lease(fixture: &Fixture, rescuer: &SyncRelay<FaultEngine>) {
    tokio::time::sleep(LEASE).await;
    let taken = rescuer.run_once().await.unwrap();
    assert_eq!((taken.claimed, taken.applied), (1, 1));
    assert_eq!(fixture.keys().await, ["1"]);
    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!((status.pending, status.dead_letters), (0, 0));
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
    crate::support::until("the managed loop to enter the hanging write", || {
        fixture.engine.entered_hangs() == 1
    })
    .await;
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
    let rescuer = SyncRelay::new(fixture.handle(short()), fixture.registry.clone());
    assert_eq!(
        rescuer.run_once().await.unwrap().claimed,
        0,
        "the write is still in flight"
    );
    taken_after_the_lease(fixture, &rescuer).await;
}

/// 手动推进的一轮在没有外部版本的引擎写入中途被调用方丢弃：在途的行同样保持租约，不在后台交还。
pub async fn an_unversioned_write_in_flight_survives_a_cancelled_manual_round(fixture: &Fixture) {
    fixture.engine.without_external_versions();
    fixture.engine.fail_batches(BatchFault::Hang, 1);
    fixture.insert(1, "one").await;
    let relay = SyncRelay::new(fixture.handle(short()), fixture.registry.clone());
    let cancelled = tokio::time::timeout(Duration::from_millis(150), relay.run_once()).await;
    assert!(cancelled.is_err(), "the round hangs in the engine");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(attempts(fixture).await, [1]);
    let rescuer = SyncRelay::new(fixture.handle(short()), fixture.registry.clone());
    assert_eq!(
        rescuer.run_once().await.unwrap().claimed,
        0,
        "the write is still in flight"
    );
    taken_after_the_lease(fixture, &rescuer).await;
}
