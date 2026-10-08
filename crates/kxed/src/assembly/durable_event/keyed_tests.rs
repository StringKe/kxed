//! 调用方 key 的 durable 发布在 SQLite Task 存储上去重，订阅者经 `durable_delivery_key` 拿到稳定投递键。

use super::emit::prepare;
use super::{AppCtxDurableEvents, EmitDurableError};
use crate::{event, on, App, AppCtx, AppErr, ConfigLoader, IdempotencyKey, InstanceTrigger};
use crate::{RuntimeConfig, TaskService, TaskSubmitError};
use kxed_core::testing::EVENT_LIMIT;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

static DELIVERED: Mutex<Vec<(u64, Option<String>)>> = Mutex::new(Vec::new());

fn log() -> MutexGuard<'static, Vec<(u64, Option<String>)>> {
    DELIVERED.lock().expect("delivery log")
}

#[event]
struct Keyed {
    n: u64,
}

#[on(Keyed, durable)]
async fn keyed_ledger(ctx: &AppCtx, event: Keyed) -> Result<(), AppErr> {
    let key = ctx
        .durable_delivery_key()
        .map(|key| key.as_str().to_owned());
    log().push((event.n, key));
    Ok(())
}

fn delivered(n: u64) -> Vec<Option<String>> {
    log()
        .iter()
        .filter(|(seen, _)| *seen == n)
        .map(|(_, key)| key.clone())
        .collect()
}

pub(super) fn runtime(db: &Path) -> RuntimeConfig {
    let url = format!("sqlite://{}?mode=rwc", db.display());
    let mut loader = ConfigLoader::testing();
    for (path, value) in [
        ("server.http.bind", "127.0.0.1:0"),
        ("server.tcp.bind", "127.0.0.1:0"),
        ("server.udp.bind", "127.0.0.1:0"),
        ("fabric.cluster.bind", "127.0.0.1:0"),
        ("fabric.gossip.bind", "127.0.0.1:0"),
        ("tasks.storage.url", url.as_str()),
    ] {
        loader = loader.with_override(path, value).expect("override");
    }
    RuntimeConfig::from_repository(loader.load().expect("load")).expect("runtime config")
}

async fn wait_until(what: &str, done: impl Fn() -> bool) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what}; delivered: {:?}", *log()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_repeated_caller_key_is_delivered_once_with_a_stable_delivery_key() {
    let directory = tempfile::tempdir().expect("tempdir");
    let running = App::new()
        .runtime_config(runtime(&directory.path().join("tasks.sqlite")))
        .start()
        .await
        .expect("start");
    let app = running.app();
    let order = IdempotencyKey::new("order-1").expect("key");

    let mut admitted = Vec::new();
    for _ in 0..2 {
        let (service, deliveries) = prepare(app, &Keyed { n: 1 }, Some(&order)).expect("prepare");
        let service: &TaskService = &service;
        for (task, options) in deliveries {
            let handle = service
                .submit(task, InstanceTrigger::Now, options)
                .await
                .expect("admit");
            admitted.push(handle.id());
        }
    }
    assert_eq!(admitted.len(), 2, "one durable subscriber, admitted twice");
    assert_eq!(
        admitted[0], admitted[1],
        "the same key resolves to one Task"
    );

    app.emit_durable_with_key(order.clone(), Keyed { n: 1 })
        .await
        .expect("a resend with the same key and content is accepted");
    let conflict = app
        .emit_durable_with_key(order.clone(), Keyed { n: 2 })
        .await
        .expect_err("the same key with other content conflicts");
    assert!(
        matches!(
            conflict,
            EmitDurableError::Submit(TaskSubmitError::IdempotencyConflict)
        ),
        "{conflict:?}"
    );
    app.emit_durable(Keyed { n: 3 }).await.expect("emit");
    app.emit_durable(Keyed { n: 3 }).await.expect("emit");

    wait_until("every admitted delivery runs", || {
        delivered(1).len() == 1 && delivered(3).len() == 2
    })
    .await;
    let unkeyed = delivered(3);
    assert!(unkeyed.iter().all(Option::is_some), "{unkeyed:?}");
    assert_ne!(unkeyed[0], unkeyed[1], "each plain emit is a new event");
    let keyed = delivered(1);
    assert!(
        keyed[0].is_some() && !unkeyed.contains(&keyed[0]),
        "{keyed:?}"
    );
    assert!(delivered(2).is_empty());
    assert_eq!(
        app.durable_delivery_key(),
        None,
        "outside a durable subscriber"
    );
    running.shutdown().await.expect("shutdown");
}
