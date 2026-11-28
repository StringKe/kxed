use crate::prelude::*;
use crate::task::RetryPolicy;
use crate::testing::TestApp;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

/// 延迟与退避都远长于用例耗时，又与共享的测试期限不同值；退避不能超过 `MAX_RETRY_BACKOFF`。
const WAIT: Duration = Duration::from_secs(9_000);
const BACKOFF: Duration = Duration::from_secs(3_000);
const DAY: Duration = Duration::from_secs(86_400);

static DELAYED_RUNS: AtomicU64 = AtomicU64::new(0);

#[derive(Serialize, Deserialize)]
struct Delayed;

#[task]
impl NormalTask for Delayed {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        DELAYED_RUNS.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

/// 延迟提交按应用时间到期：没拨时钟时 `drain_tasks` 不等它也不执行，前移到到期时刻后执行一次。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_delayed_task_runs_once_the_app_clock_reaches_its_due_time() {
    let app = TestApp::start(App::new()).await.unwrap();
    app.app().submit(Delayed).after(WAIT).await.unwrap();
    app.drain_tasks().await;
    let before = DELAYED_RUNS.load(Ordering::SeqCst);
    app.clock().travel(WAIT);
    let report = app.drain_tasks().await;
    let after = DELAYED_RUNS.load(Ordering::SeqCst);
    app.shutdown().await.unwrap();
    assert_eq!((before, after, report.succeeded), (0, 1, 1));
}

static HELD_STARTS: AtomicU64 = AtomicU64::new(0);
static HELD_RELEASED: AtomicBool = AtomicBool::new(false);
static WITNESS_RUNS: AtomicU64 = AtomicU64::new(0);

#[derive(Serialize, Deserialize)]
struct Held;

#[task]
impl NormalTask for Held {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        HELD_STARTS.fetch_add(1, Ordering::SeqCst);
        while !HELD_RELEASED.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Witness;

#[task]
impl NormalTask for Witness {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        WITNESS_RUNS.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

/// 租约按存储时钟：执行中的任务在应用时钟前移一天后租约照常有效，不会被重复领取。
/// 前移之后才提交的 Witness 被领取执行，证明前移之后至少有一轮领取与执行中的任务同时存在。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_running_task_keeps_its_lease_when_the_app_clock_travels() {
    let app = TestApp::start(App::new()).await.unwrap();
    app.app().submit(Held).await.unwrap();
    app.wait_until("the held task started", |_| {
        HELD_STARTS.load(Ordering::SeqCst) == 1
    })
    .await;
    app.clock().travel(DAY);
    app.app().submit(Witness).await.unwrap();
    app.wait_until("the witness ran", |_| {
        WITNESS_RUNS.load(Ordering::SeqCst) == 1
    })
    .await;
    let starts = HELD_STARTS.load(Ordering::SeqCst);
    HELD_RELEASED.store(true, Ordering::SeqCst);
    let report = app.drain_tasks().await;
    app.shutdown().await.unwrap();
    assert_eq!((starts, report.succeeded), (1, 2));
}

static FLAKY_ATTEMPTS: AtomicU64 = AtomicU64::new(0);

#[derive(Serialize, Deserialize)]
struct Flaky;

#[task]
impl NormalTask for Flaky {
    async fn run(self, _: &TaskCtx) -> Result<(), String> {
        match FLAKY_ATTEMPTS.fetch_add(1, Ordering::SeqCst) {
            0 => Err("first attempt".to_owned()),
            _ => Ok(()),
        }
    }
}

/// 重试退避按应用时间到期：首次失败进入退避后，未拨动时钟期间保持挂起，前移两倍退避时长后第二次执行成功。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retry_backoff_ends_when_the_app_clock_travels_past_it() {
    let app = TestApp::start(App::new()).await.unwrap();
    app.app()
        .submit(Flaky)
        .retry(RetryPolicy::fixed(2, BACKOFF).idempotent())
        .await
        .unwrap();
    app.drain_tasks().await;
    let waiting = FLAKY_ATTEMPTS.load(Ordering::SeqCst);
    app.clock().travel(2 * BACKOFF);
    let report = app.drain_tasks().await;
    let attempts = FLAKY_ATTEMPTS.load(Ordering::SeqCst);
    app.shutdown().await.unwrap();
    assert_eq!((waiting, attempts, report.succeeded), (1, 2, 1));
}
