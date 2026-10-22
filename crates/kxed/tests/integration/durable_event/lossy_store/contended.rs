use super::super::{config, count, record, sqlite_url, use_log, wait_for};
use super::LossyStore;
use kxed::prelude::*;
use std::sync::atomic::Ordering;
use std::sync::Arc;

#[event]
pub struct Contended {
    pub n: u64,
}

#[on(Contended, durable)]
async fn contended_ledger(event: Contended) -> std::result::Result<(), AppErr> {
    record("contended", event.n);
    Ok(())
}

/// 提示触发的领取只因持锁跳过而空手时提示已被消费：idle poll 设成 20 分钟，记录仍要在存储退避（1s）后被重领执行。
/// SQLite 不会持锁跳过，由 `LossyStore::contending` 交还第一次领到的记录并报告 `contended` 来构造。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_contended_empty_claim_is_retried_after_the_storage_backoff_not_the_idle_poll() {
    let directory = tempfile::tempdir().expect("tempdir");
    let log = directory.path().join("durable.log");
    use_log(log.clone());
    let db = directory.path().join("tasks.sqlite");
    let store_config = kxed::task::storage::SqlTaskStoreConfig {
        url: sqlite_url(&db).into(),
        ..Default::default()
    };
    let inner = kxed::task::storage::SqlTaskStore::connect(&store_config)
        .await
        .expect("connect store");
    let store = Arc::new(LossyStore::contending(inner));
    let loader = config(&db, None)
        .with_override("tasks.storage.lease_duration", "1h")
        .expect("lease override")
        .with_override("tasks.storage.poll_interval", "20m")
        .expect("poll override");
    let running = App::new()
        .config(loader)
        .task_store(store.clone())
        .start()
        .await
        .expect("start");

    running
        .app()
        .emit(Contended { n: 500 })
        .await
        .expect("emit");

    wait_for(
        &log,
        "the record skipped behind a lock is claimed again after the storage backoff",
        |log| count(log, "contended", 500) == 1,
    )
    .await;
    assert!(!store.contend_next_claim.load(Ordering::Acquire));
    assert_eq!(store.claimed_after_contention.load(Ordering::Acquire), 1);
    running.shutdown().await.expect("shutdown");
}
