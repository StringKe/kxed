//! 限额的观察面：`narrow` 队列里的 `Narrow` 停在闸门上并记同时执行的条数，`Serial` 声明 `global_concurrency = 1` 并记每次执行的起止时刻，`Metered` 声明 `rate = "2/1h"` 并记本进程开始执行的条数。

use kxed::http::Router;
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use kxed::tokio::sync::watch;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 比任何一次调度间隔都长，限额失效时两次执行的区间必然重叠。
const HOLD: Duration = Duration::from_millis(100);

pub(crate) struct Limits {
    gate: watch::Sender<bool>,
    running: AtomicU64,
    peak: AtomicU64,
    finished: AtomicU64,
    spans: Mutex<Vec<(u64, u64)>>,
    metered: AtomicU64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            gate: watch::channel(false).0,
            running: AtomicU64::new(0),
            peak: AtomicU64::new(0),
            finished: AtomicU64::new(0),
            spans: Mutex::new(Vec::new()),
            metered: AtomicU64::new(0),
        }
    }
}

fn micros() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |elapsed| {
        u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX)
    })
}

/// 闸门打开前一直占着一个并发名额。
#[derive(Serialize, Deserialize)]
pub(crate) struct Narrow {
    pub(crate) order: u64,
}

#[task(queue = "narrow")]
impl NormalTask for Narrow {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        let limits = ctx.require_state::<Limits>()?;
        let running = limits.running.fetch_add(1, Ordering::AcqRel) + 1;
        limits.peak.fetch_max(running, Ordering::AcqRel);
        let mut gate = limits.gate.subscribe();
        let _ = gate.wait_for(|open| *open).await;
        limits.running.fetch_sub(1, Ordering::AcqRel);
        limits.finished.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }
}

/// 共用存储的全部进程合计同时只执行一条。
#[derive(Serialize, Deserialize)]
pub(crate) struct Serial {
    pub(crate) order: u64,
}

#[task(global_concurrency = 1)]
impl NormalTask for Serial {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        let limits = ctx.require_state::<Limits>()?;
        let started = micros();
        kxed::tokio::time::sleep(HOLD).await;
        limits
            .spans
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((started, micros()));
        Ok(())
    }
}

/// 窗口远长于用例，共用存储的全部进程合计只能开始 2 条。
#[derive(Serialize, Deserialize)]
pub(crate) struct Metered {
    pub(crate) order: u64,
}

#[task(rate = "2/1h")]
impl NormalTask for Metered {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        let limits = ctx.require_state::<Limits>()?;
        limits.metered.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }
}

pub(crate) fn routes(router: &mut Router) {
    router.group("/smoke", |smoke| {
        smoke
            .route("/narrow/{order}", post(narrow))
            .route("/serial/{order}", post(serial))
            .route("/metered/{order}", post(metered))
            .route("/gate/{state}", post(set_gate))
            .route("/limits", get(report))
            .route("/queues/{name}", get(queue));
    });
}

async fn narrow(ctx: AppCtx, Path(order): Path<u64>) -> Result<StatusCode, AppErr> {
    ctx.submit(Narrow { order }).await?;
    Ok(StatusCode::ACCEPTED)
}

async fn serial(ctx: AppCtx, Path(order): Path<u64>) -> Result<StatusCode, AppErr> {
    ctx.submit(Serial { order }).await?;
    Ok(StatusCode::ACCEPTED)
}

async fn metered(ctx: AppCtx, Path(order): Path<u64>) -> Result<StatusCode, AppErr> {
    ctx.submit(Metered { order }).await?;
    Ok(StatusCode::ACCEPTED)
}

async fn set_gate(ctx: AppCtx, Path(state): Path<String>) -> Result<StatusCode, AppErr> {
    let open = match state.as_str() {
        "open" => true,
        "closed" => false,
        _ => return Err(AppErr::bad_request("gate state is open or closed")),
    };
    ctx.require_state::<Limits>()?.gate.send_replace(open);
    Ok(StatusCode::NO_CONTENT)
}

async fn report(ctx: AppCtx) -> Result<Json<Value>, AppErr> {
    let limits = ctx.require_state::<Limits>()?;
    let spans = limits.spans.lock().unwrap_or_else(PoisonError::into_inner);
    Ok(Json(json!({
        "running": limits.running.load(Ordering::Acquire),
        "peak": limits.peak.load(Ordering::Acquire),
        "finished": limits.finished.load(Ordering::Acquire),
        "spans": *spans,
        "metered": limits.metered.load(Ordering::Acquire),
    })))
}

/// `queue_states` 读回共享控制行，所以这里看到的是写入之后本进程已经跟上的并发。
async fn queue(ctx: AppCtx, Path(name): Path<String>) -> Result<Json<Value>, AppErr> {
    let states = ctx.tasks()?.queue_states().await?;
    let state = states.into_iter().find(|state| state.name == name);
    Ok(Json(json!({
        "concurrency": state.as_ref().and_then(|state| state.concurrency),
        "running": state.map(|state| state.running),
    })))
}
