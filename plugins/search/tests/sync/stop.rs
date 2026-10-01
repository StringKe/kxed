use crate::engine::BatchFault;
use crate::fixture::{settings, Fixture};
use kxed_core::plugin::PluginStopSignal;
use kxed_plugin_seaorm::sea_orm::{ConnectionTrait, Statement, TransactionTrait};
use kxed_plugin_search::sync::{SyncRelay, SyncSettings, OUTBOX_TABLE};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 空闲的托管循环先收到 stop、drain 随后才调用 `stop_by`：交还租约以发布的 `release` 为界，不按四分之一租约。
pub async fn an_idle_relay_surrenders_by_a_release_published_after_stop(fixture: &Fixture) {
    let idle = SyncSettings {
        lease: Duration::from_secs(4),
        poll_interval: Duration::from_secs(10),
        ..settings()
    };
    fixture.engine.fail_batches(BatchFault::Hang, 1);
    fixture.insert(1, "one").await;
    let relay = Arc::new(SyncRelay::new(
        fixture.handle(idle),
        fixture.registry.clone(),
    ));
    let (signal, stop) = PluginStopSignal::new();
    let task = tokio::spawn(relay.clone().run(stop));
    tokio::time::sleep(Duration::from_millis(3_300)).await;
    assert!(!task.is_finished());

    let blocker = fixture.db.begin().await.unwrap();
    let lock = format!("UPDATE {OUTBOX_TABLE} SET attempts = attempts");
    blocker
        .execute_raw(Statement::from_string(
            fixture.db.get_database_backend(),
            lock,
        ))
        .await
        .unwrap();
    let cancelled = Instant::now();
    signal.cancel();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let now = Instant::now();
    relay.stop_by(now, now + Duration::from_millis(200));
    tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .expect("surrender is bounded")
        .unwrap()
        .unwrap();
    let elapsed = cancelled.elapsed();
    blocker.rollback().await.unwrap();
    assert!(
        elapsed < Duration::from_millis(600),
        "surrender waited {elapsed:?} instead of the published release deadline"
    );
}
