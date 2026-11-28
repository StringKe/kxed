//! 命令验证用的 Task 面：带死信的 `Settle` 与 `Refund`、一份命名 Cron 与三种投递的 Event 订阅，执行副作用经 HTTP 读回。

use kxed::http::Router;
use kxed::net::Ws;
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

pub(crate) const CRON_NAME: &str = "smoke-new-year";
/// 每年 1 月 1 日零点：测试期间不会自然到期，`cron run` 前后的下次触发时间只由计划本身决定。
pub(crate) const CRON_EXPRESSION: &str = "0 0 0 1 1 *";
/// 远长于任何一轮测试，`task show` 与 `task cancel` 面对的 Task 一直停在 `Scheduled`。
const LATER: Duration = Duration::from_secs(3600);

/// 关闭期间 `Settle` 以业务错误失败并直接进入死信；打开后执行的每一次都计数。
pub(crate) struct Ledger {
    open: AtomicBool,
    settled: AtomicU64,
    reminded: AtomicU64,
    events: AtomicU64,
}

impl Default for Ledger {
    fn default() -> Self {
        Self {
            open: AtomicBool::new(true),
            settled: AtomicU64::new(0),
            reminded: AtomicU64::new(0),
            events: AtomicU64::new(0),
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Settle {
    pub(crate) order: u64,
}

#[task(dead_letter)]
impl NormalTask for Settle {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        let ledger = open_ledger(ctx, self.order)?;
        ledger.settled.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }
}

/// 第二个带死信的声明：按声明过滤的死信命令要证明不碰别的声明。执行不计数，`settled` 只数 `Settle`。
#[derive(Serialize, Deserialize)]
pub(crate) struct Refund {
    pub(crate) order: u64,
}

#[task(dead_letter)]
impl NormalTask for Refund {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        open_ledger(ctx, self.order).map(drop)
    }
}

/// `reminders` 队列里带重试、不带死信的声明：暂停 `default` 队列时它照常执行，也是「重试缺死信」告警的对象。
#[derive(Serialize, Deserialize)]
pub(crate) struct Remind {
    pub(crate) order: u64,
}

#[task(queue = "reminders", retry = "at_least_once")]
impl NormalTask for Remind {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        let ledger = ctx.require_state::<Ledger>()?;
        ledger.reminded.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }
}

fn open_ledger(ctx: &TaskCtx, order: u64) -> Result<std::sync::Arc<Ledger>, AppErr> {
    let ledger = ctx.require_state::<Ledger>()?;
    if ledger.open.load(Ordering::Acquire) {
        Ok(ledger)
    } else {
        Err(AppErr::new(
            StatusCode::BAD_GATEWAY,
            format!("ledger is closed for order {order}"),
        ))
    }
}

#[event]
pub(crate) struct Settled {
    pub(crate) order: u64,
}

#[on(Settled)]
async fn count_once(ctx: &AppCtx, _: Settled) {
    if let Some(ledger) = ctx.state::<Ledger>() {
        ledger.events.fetch_add(1, Ordering::AcqRel);
    }
}

#[on(Settled, every_process)]
async fn observe_every_process(_: Settled) {}

#[on(Settled, durable)]
async fn observe_durably(_: Settled) -> Result<(), AppErr> {
    Ok(())
}

pub(crate) fn routes(router: &mut Router) {
    router.group("/smoke", |smoke| {
        smoke
            .route("/settle/{order}", post(settle))
            .route("/settle/{order}/later", post(settle_later))
            .route("/refund/{order}", post(refund))
            .route("/remind/{order}", post(remind))
            .route("/ledger", get(ledger))
            .route("/ledger/{state}", post(set_ledger))
            .route("/events/{order}", post(emit))
            .ws("/ws", accept);
    });
}

fn accepted(id: impl Serialize) -> (StatusCode, Json<Value>) {
    (StatusCode::ACCEPTED, Json(json!({ "task_id": id })))
}

async fn settle(ctx: AppCtx, Path(order): Path<u64>) -> Result<(StatusCode, Json<Value>), AppErr> {
    let handle = ctx.submit(Settle { order }).await?;
    Ok(accepted(handle.id()))
}

async fn refund(ctx: AppCtx, Path(order): Path<u64>) -> Result<(StatusCode, Json<Value>), AppErr> {
    let handle = ctx.submit(Refund { order }).await?;
    Ok(accepted(handle.id()))
}

async fn remind(ctx: AppCtx, Path(order): Path<u64>) -> Result<(StatusCode, Json<Value>), AppErr> {
    let handle = ctx.submit(Remind { order }).await?;
    Ok(accepted(handle.id()))
}

async fn settle_later(
    ctx: AppCtx,
    Path(order): Path<u64>,
) -> Result<(StatusCode, Json<Value>), AppErr> {
    let handle = ctx.submit(Settle { order }).after(LATER).await?;
    Ok(accepted(handle.id()))
}

async fn ledger(ctx: AppCtx) -> Result<Json<Value>, AppErr> {
    let ledger = ctx.require_state::<Ledger>()?;
    Ok(Json(json!({
        "open": ledger.open.load(Ordering::Acquire),
        "settled": ledger.settled.load(Ordering::Acquire),
        "reminded": ledger.reminded.load(Ordering::Acquire),
        "events": ledger.events.load(Ordering::Acquire),
    })))
}

async fn set_ledger(ctx: AppCtx, Path(state): Path<String>) -> Result<StatusCode, AppErr> {
    let open = match state.as_str() {
        "open" => true,
        "closed" => false,
        _ => return Err(AppErr::bad_request("ledger state is open or closed")),
    };
    ctx.require_state::<Ledger>()?
        .open
        .store(open, Ordering::Release);
    Ok(StatusCode::NO_CONTENT)
}

async fn emit(ctx: AppCtx, Path(order): Path<u64>) -> Result<StatusCode, AppErr> {
    ctx.emit(Settled { order }).await?;
    Ok(StatusCode::ACCEPTED)
}

async fn accept(_socket: Ws) -> Result<(), AppErr> {
    Ok(())
}
