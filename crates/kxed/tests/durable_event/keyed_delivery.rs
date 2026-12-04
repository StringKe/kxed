//! `emit(..).key(..)` 对同一事件只投递一次 durable 订阅，durable 订阅首参取 `&TaskCtx` 拿到稳定的投递键；
//! 同时验证 `sqlite::memory:` 在含 `#[on(E, durable)]` 订阅者的二进制里会被 `config check` 与 `App::start` 前置拒绝。

use kxed::prelude::*;
use std::sync::Mutex;
use std::time::Duration;

static RECEIPTS: Mutex<Vec<(u32, String)>> = Mutex::new(Vec::new());

#[event]
struct OrderPaid {
    order: u32,
}

#[on(OrderPaid, durable)]
async fn record_receipt(ctx: &TaskCtx, event: OrderPaid) -> Result<(), AppErr> {
    RECEIPTS
        .lock()
        .unwrap()
        .push((event.order, ctx.delivery_key().to_string()));
    Ok(())
}

async fn until(what: &str, done: impl Fn() -> bool) {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what}"));
}

fn receipts(order: u32) -> Vec<String> {
    RECEIPTS
        .lock()
        .unwrap()
        .iter()
        .filter(|(seen, _)| *seen == order)
        .map(|(_, key)| key.clone())
        .collect()
}

fn base_config(tasks_url: &str) -> ConfigLoader {
    ConfigLoader::testing()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .and_then(|loader| loader.with_override("fabric.gossip.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.http.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.tcp.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.udp.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("tasks.storage.url", tasks_url))
        .expect("config overrides")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_keyed_durable_event_is_delivered_once_with_a_stable_delivery_key() {
    let directory = tempfile::tempdir().expect("tempdir");
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("tasks.sqlite").display()
    );
    let running = App::new()
        .config(base_config(&url))
        .start()
        .await
        .expect("start");

    running
        .emit(OrderPaid { order: 10 })
        .key("order-10")
        .await
        .expect("emit");
    until("the keyed event is delivered", || receipts(10).len() == 1).await;
    running
        .emit(OrderPaid { order: 10 })
        .key("order-10")
        .await
        .expect("a resend with the same key is accepted");
    // 换一个 key 的事件在重发之后接纳，它执行完时重发若被接纳也早已执行。
    running
        .emit(OrderPaid { order: 11 })
        .key("order-11")
        .await
        .expect("emit");
    until("the witness event is delivered", || receipts(11).len() == 1).await;
    let first = receipts(10);
    assert_eq!(first.len(), 1, "{first:?}");
    assert_ne!(first[0], receipts(11)[0]);
    running.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn in_memory_sqlite_is_rejected_by_preflight_and_start() {
    let report = App::new()
        .config(base_config("sqlite::memory:"))
        .check_config();
    assert!(!report.is_ok(), "check_config must reject sqlite::memory:");
    let text = report.to_string();
    assert!(text.contains("#[on(E, durable)]"), "{text}");
    assert!(text.contains("sqlite::memory:"), "{text}");

    let err = App::new()
        .config(base_config("sqlite::memory:"))
        .start()
        .await
        .err()
        .expect("App::start must reject sqlite::memory:");
    assert!(err.to_string().contains("#[on(E, durable)]"), "{err}");
}
