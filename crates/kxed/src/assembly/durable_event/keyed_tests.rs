//! 调用方 key 的 durable 发布在 SQLite Task 存储上去重，订阅者经 `TaskCtx::delivery_key` 拿到稳定投递键。

use super::emit::prepare;
use super::{AppCtxDurableEvents, EmitDurableError};
use crate::{event, on, App, AppCtx, AppErr};
use kxed_core::testing::EVENT_LIMIT;
use kxed_core::ConfigLoader;
use kxed_task::{AppCtxTasks as _, IdempotencyKey, TaskCtx, TaskSubmitError};
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

static DELIVERED: Mutex<Vec<(u64, String)>> = Mutex::new(Vec::new());

fn log() -> MutexGuard<'static, Vec<(u64, String)>> {
    DELIVERED.lock().expect("delivery log")
}

#[event]
struct Keyed {
    n: u64,
}

#[on(Keyed, durable)]
async fn keyed_ledger(ctx: &TaskCtx, event: Keyed) -> Result<(), AppErr> {
    log().push((event.n, ctx.delivery_key().as_str().to_owned()));
    Ok(())
}

fn delivered(n: u64) -> Vec<String> {
    log()
        .iter()
        .filter(|(seen, _)| *seen == n)
        .map(|(_, key)| key.clone())
        .collect()
}

pub(super) fn runtime(db: &Path) -> ConfigLoader {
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
    loader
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
        .config(runtime(&directory.path().join("tasks.sqlite")))
        .start()
        .await
        .expect("start");
    let app: &AppCtx = running.as_ref();
    let order = IdempotencyKey::new("order-1").expect("key");

    let mut admitted = Vec::new();
    for _ in 0..2 {
        let deliveries = prepare(app, &Keyed { n: 1 }, Some(&order)).expect("prepare");
        for (task, key) in deliveries {
            let handle = app.submit(task).key(key).await.expect("admit");
            admitted.push(handle.id());
        }
    }
    assert_eq!(admitted.len(), 2, "one durable subscriber, admitted twice");
    assert_eq!(
        admitted[0], admitted[1],
        "the same key resolves to one Task"
    );

    app.emit_durable(Keyed { n: 1 })
        .key("order-1")
        .await
        .expect("a resend with the same key and content is accepted");
    let conflict = app
        .emit_durable(Keyed { n: 2 })
        .key("order-1")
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
    assert_ne!(unkeyed[0], unkeyed[1], "each plain emit is a new event");
    let keyed = delivered(1);
    assert!(!unkeyed.contains(&keyed[0]), "{keyed:?}");
    assert!(delivered(2).is_empty());
    running.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn an_invalid_caller_key_is_rejected_when_awaited() {
    let app = AppCtx::new(kxed_core::plugin::AppState::default());
    let error = app
        .emit_durable(Keyed { n: 4 })
        .key("")
        .await
        .expect_err("an empty key is not an idempotency key");
    assert!(
        matches!(
            error,
            EmitDurableError::Submit(TaskSubmitError::InvalidOptions(_))
        ),
        "{error:?}"
    );
}
