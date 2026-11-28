use super::{finish, start_app};
use crate::run::{saturate, LoadFuture, Outcome, Overflow, Plan, Report};
use kxed::__private::{
    __event_codec, __inventory, EventCodecRegistration, EventJsonError, EventOn, EventOnOutcome,
    OnDelivery, OnFuture,
};
use kxed::app::AppCtxAccess as _;
use kxed::error::Reject;
use kxed::{bytes::Bytes, AppCtx};
use kxed_runtime::event::EventService;
use std::any::Any;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

const ITEMS: &str = "kxed-saturate::event::items";
const STALLED: &str = "kxed-saturate::event::stalled";
/// 17 条恰好压在单 subscriber 1MiB 之下；bulk subscriber 合计容量高于进程 64MiB，进程预算必然先满。
const BULK_PAYLOAD: usize = 60 * 1024;
/// 进程预算按 60KiB 整块占满后恒余至少 14KiB，小 payload 不受进程预算影响，只能撞 256 条上限。
const SMALL_PAYLOAD: usize = 8;
const HANDLER_DELAY: Duration = Duration::from_millis(20);

static SLOWED: AtomicBool = AtomicBool::new(false);
static HANDLED: AtomicU64 = AtomicU64::new(0);

type DeliveryTask = dyn Any + Send + Sync;

fn no_json(_body: &[u8]) -> Result<Bytes, EventJsonError> {
    Err(EventJsonError::MissingCodec)
}

/// 超限窗口内每条投递占住 subscriber 20ms，队列与字节预算持续满载；窗口外立即完成。
fn slow<'a>(_payload: Bytes, _app: &'a AppCtx, _task: Option<&'a DeliveryTask>) -> OnFuture<'a> {
    Box::pin(async {
        if SLOWED.load(Ordering::Acquire) {
            tokio::time::sleep(HANDLER_DELAY).await;
        }
        HANDLED.fetch_add(1, Ordering::Relaxed);
        EventOnOutcome::Handled
    })
}

/// 窗口内不消费：它的 1MiB 一旦占满，进程预算有空位时的投递只能被 subscriber 字节上限拒绝。
fn stalled<'a>(_payload: Bytes, _app: &'a AppCtx, _task: Option<&'a DeliveryTask>) -> OnFuture<'a> {
    Box::pin(async {
        while SLOWED.load(Ordering::Acquire) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        HANDLED.fetch_add(1, Ordering::Relaxed);
        EventOnOutcome::Handled
    })
}

macro_rules! subscriber {
    ($identity:expr, $call:expr) => {
        __inventory::submit! {
            EventCodecRegistration { name: $identity, explicit: true, source: $identity, codec: __event_codec($identity), json: no_json }
        }
        __inventory::submit! {
            EventOn { event: $identity, handler: $identity, delivery: OnDelivery::EveryProcess, call: $call }
        }
    };
}

macro_rules! bulk {
    ($($index:literal)*) => {
        $(subscriber!(concat!("kxed-saturate::event::bulk::", $index), slow);)*
        const BULK: &[&str] = &[$(concat!("kxed-saturate::event::bulk::", $index)),*];
    };
}

subscriber!(ITEMS, slow);
subscriber!(STALLED, stalled);
bulk!(
    0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33 34 35
    36 37 38 39 40 41 42 43 44 45 46 47 48 49 50 51 52 53 54 55 56 57 58 59 60 61 62 63 64 65 66 67 68 69 70 71
);

/// 单发布者：本机 fanout 的丢弃不改变 `emit` 返回值，只能用 `drop_total` 前后差判定这一次是否被拒，并发发布会互相串账。
fn emit(service: &EventService, turn: u64) -> Result<Outcome, String> {
    let (identity, len) = match (turn % (BULK.len() as u64 + 2)) as usize {
        0 => (ITEMS, SMALL_PAYLOAD),
        1 => (STALLED, BULK_PAYLOAD),
        slot => (BULK[slot - 2], BULK_PAYLOAD),
    };
    let dropped = service.metrics_snapshot().drop_total;
    match service.emit_encoded(identity, Bytes::from(vec![turn as u8; len])) {
        Ok(()) if service.metrics_snapshot().drop_total > dropped => Ok(Outcome::Rejected),
        Ok(()) => Ok(Outcome::Accepted),
        Err(Reject::Busy) => Ok(Outcome::Rejected),
        Err(other) => Err(format!("emit {identity}: {other:?}")),
    }
}

pub(in crate::drivers) async fn subscribers(window: Duration) -> Result<Report, String> {
    let running = start_app(&[]).await?;
    let report = match running.state::<EventService>() {
        Some(service) => {
            SLOWED.store(true, Ordering::Release);
            let report = drive(window, service).await;
            SLOWED.store(false, Ordering::Release);
            report
        }
        None => Err("App omitted EventService".into()),
    };
    finish(running, report).await
}

async fn drive(window: Duration, service: Arc<EventService>) -> Result<Report, String> {
    let turn = Arc::new(AtomicU64::new(0));
    let load = {
        let service = service.clone();
        move || -> LoadFuture {
            let outcome = emit(&service, turn.fetch_add(1, Ordering::Relaxed));
            Box::pin(async move {
                tokio::task::yield_now().await;
                outcome
            })
        }
    };
    let probe = recovered(service);
    let plan = Plan {
        concurrency: 1,
        p99_limit: Duration::from_millis(50),
        overflow: Overflow::Rejects,
    };
    saturate(window, plan, load, probe).await
}

async fn recovered(service: Arc<EventService>) -> Result<(), String> {
    let metrics = service.metrics_snapshot();
    if metrics.process_byte_reject_total == 0
        || metrics.subscriber_byte_reject_total == 0
        || metrics.subscriber_item_reject_total == 0
    {
        return Err(format!("not every Event budget rejected: {metrics:?}"));
    }
    SLOWED.store(false, Ordering::Release);
    while service.metrics_snapshot().in_flight_bytes != 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let handled = HANDLED.load(Ordering::Acquire);
    service
        .emit_encoded(ITEMS, Bytes::from_static(b"recovery"))
        .map_err(|error| format!("recovery emit: {error:?}"))?;
    while HANDLED.load(Ordering::Acquire) <= handled {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    Ok(())
}
