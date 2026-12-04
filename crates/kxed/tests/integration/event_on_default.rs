//! `#[on(E)]` 缺省只在 emit 所在进程执行一次，可以直接提交 Task；`every_process` 订阅里提交 Task 被拒，报错写出改法。

use kxed::prelude::*;
use kxed::task::TaskSubmitError;
use std::sync::Mutex;
use std::time::Duration;

static FOLLOW_UPS: Mutex<Vec<u32>> = Mutex::new(Vec::new());
static REFUSED: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[event]
struct OrderPlaced {
    order: u32,
}

#[event]
struct CacheInvalidated {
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

async fn until(what: &str, done: impl Fn() -> bool) {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what}"));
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
