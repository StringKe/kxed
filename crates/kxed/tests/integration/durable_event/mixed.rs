//! 一次 `ctx.emit` 按订阅者种类投递全部订阅者：durable 订阅者经持久 Task，缺省订阅者按普通投递，发布方不必知道订阅者的种类；
//! 没有 durable 订阅者时不要求 Task 存储，结局与普通投递相同。

use super::{app, count, record, use_log, wait_for};
use kxed::prelude::*;
use kxed_runtime::event::EventService;
use std::sync::atomic::{AtomicU64, Ordering};

static CACHE_ONLY_RAN: AtomicU64 = AtomicU64::new(0);

#[event]
pub struct Receipted {
    pub n: u64,
}

#[on(Receipted, durable)]
async fn receipt_mail(event: Receipted) -> std::result::Result<(), AppErr> {
    record("receipt-mail", event.n);
    Ok(())
}

#[on(Receipted)]
async fn receipt_cache(event: Receipted) {
    record("receipt-cache", event.n);
}

#[event]
pub struct CacheOnly {
    pub n: u64,
}

#[on(CacheOnly)]
async fn cache_only(_: CacheOnly) {
    CACHE_ONLY_RAN.fetch_add(1, Ordering::Relaxed);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_emit_runs_durable_and_default_subscribers() {
    let directory = tempfile::tempdir().expect("tempdir");
    let log = directory.path().join("durable.log");
    use_log(log.clone());
    let running = app(&directory.path().join("tasks.sqlite"), None)
        .start()
        .await
        .expect("start");
    running.app().emit(Receipted { n: 1 }).await.expect("emit");
    wait_for(&log, "both kinds of subscriber run", |log| {
        count(log, "receipt-mail", 1) == 1 && count(log, "receipt-cache", 1) == 1
    })
    .await;
    let skipped = running
        .app()
        .state::<EventService>()
        .expect("event service")
        .metrics_snapshot()
        .durable_skip_total;
    assert_eq!(skipped, 0, "ctx.emit never skips a durable subscriber");
    running.shutdown().await.expect("shutdown");
}

#[cfg(feature = "testing")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_durable_subscribers_emit_needs_no_task_storage() {
    let fabric = kxed_runtime::fabric::FabricHandle::local_only(
        kxed_runtime::fabric::CountingHandler::new(),
    )
    .await;
    let mut running = kxed::testing::PluginHarness::new()
        .state(fabric.clone())
        .plugin(kxed_runtime::task::TaskPlugin::new(
            kxed_runtime::task::TaskSettings::default(),
        ))
        .plugin(kxed_runtime::event::EventPlugin::new())
        .boot()
        .await
        .expect("boot");
    running
        .app()
        .emit(CacheOnly { n: 1 })
        .key("ignored-without-durable-subscribers")
        .await
        .expect("an event without durable subscribers needs no Task storage");
    tokio::time::timeout(super::EVENT_LIMIT, async {
        while CACHE_ONLY_RAN.load(Ordering::Relaxed) == 0 {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the default subscriber runs");
    running.shutdown().await.expect("shutdown");
    fabric.shutdown().await;
}
