//! `#[on(E)]` 缺省只在 emit 所在进程执行一次，可以直接提交 Task；`every_process` 订阅里提交 Task 被拒，报错写出改法；
//! `emit(..).key(..)` 对同一事件只投递一次 durable 订阅，durable 订阅首参取 `&TaskCtx` 拿到稳定的投递键。

use kxed::prelude::*;
use kxed::task::TaskSubmitError;
use std::sync::Mutex;
use std::time::Duration;

static FOLLOW_UPS: Mutex<Vec<u32>> = Mutex::new(Vec::new());
static REFUSED: Mutex<Vec<String>> = Mutex::new(Vec::new());
static RECEIPTS: Mutex<Vec<(u32, String)>> = Mutex::new(Vec::new());

#[event]
struct OrderPlaced {
    order: u32,
}

#[event]
struct CacheInvalidated {
    order: u32,
}

#[event]
struct OrderPaid {
    order: u32,
}

#[derive(Serialize, Deserialize)]
struct FollowUp {
    order: u32,
}

#[task]
impl NormalTask for FollowUp {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        FOLLOW_UPS.lock().unwrap().push(self.order);
        Ok(())
    }
}

#[on(OrderPlaced)]
async fn schedule_follow_up(ctx: &AppCtx, event: OrderPlaced) -> Result<(), AppErr> {
    ctx.submit(FollowUp { order: event.order }).await?;
    Ok(())
}

#[on(CacheInvalidated, every_process)]
async fn refuse_follow_up(ctx: &AppCtx, event: CacheInvalidated) {
    let refused = ctx.submit(FollowUp { order: event.order }).await;
    if let Err(error @ TaskSubmitError::ForbiddenOrigin) = refused {
        REFUSED.lock().unwrap().push(error.to_string());
    }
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_default_subscriber_submits_tasks_and_an_every_process_one_is_told_how_to_fix_it() {
    let running = App::new()
        .config(crate::ephemeral::config())
        .start()
        .await
        .expect("start");
    running.emit(OrderPlaced { order: 1 }).await.expect("emit");
    until("the default subscriber's Task runs", || {
        FOLLOW_UPS.lock().unwrap().contains(&1)
    })
    .await;

    running
        .emit(CacheInvalidated { order: 2 })
        .await
        .expect("emit");
    until("the every_process subscriber is refused", || {
        !REFUSED.lock().unwrap().is_empty()
    })
    .await;
    let refused = REFUSED.lock().unwrap()[0].clone();
    assert!(refused.contains("#[on(E, durable)]"), "{refused}");
    assert!(!FOLLOW_UPS.lock().unwrap().contains(&2));
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_keyed_durable_event_is_delivered_once_with_a_stable_delivery_key() {
    let directory = tempfile::tempdir().expect("tempdir");
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("tasks.sqlite").display()
    );
    let running = App::new()
        .config(
            crate::ephemeral::config()
                .with_override("tasks.storage.url", url)
                .expect("override"),
        )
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
