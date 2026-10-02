//! `Resident::tick` 的合同：只在 owner 进程上跑、与 `handle` 串行、失败不停用
//! 实体、不延长空闲寿命、让出之后立刻停止。

use crate::contract::{Resident, ResidentCtx, ResidentFuture};
use crate::service::RouteTarget;
use crate::{ResidentId, ResidentService, ResidentSettings};
use kxed_core::plugin::AppState;
use kxed_fabric::NodeId;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

mod callback_metrics;
mod interruption;
mod tick_interruption;
mod tick_metrics;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Unit;

macro_rules! trivial_resident {
    ($name:ident, $kind:expr, $namespace:literal, $idle:expr, $tick:expr) => {
        impl Resident for $name {
            type Call = Unit;
            type Reply = Unit;
            type Error = Unit;
            const NAMESPACE: &'static str = $namespace;
            const KIND: u16 = $kind;
            const VERSION: u32 = 1;
            const MAX_ENCODED_CALL_BYTES: usize = 64;
            const MAX_ENCODED_REPLY_BYTES: usize = 64;
            const IDLE_TIMEOUT: Duration = $idle;
            const TICK_INTERVAL: Duration = $tick;

            fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
                Box::pin(async { Ok($name) })
            }

            fn handle<'a>(
                &'a mut self,
                _call: Unit,
                _ctx: &'a ResidentCtx,
            ) -> ResidentFuture<'a, Result<Unit, Unit>> {
                Box::pin(async {
                    $name::on_handle();
                    Ok(Unit)
                })
            }

            fn tick<'a>(
                &'a mut self,
                _ctx: &'a ResidentCtx,
            ) -> ResidentFuture<'a, Result<(), Unit>> {
                Box::pin($name::on_tick())
            }
        }
    };
}

fn settings() -> ResidentSettings {
    ResidentSettings {
        call_timeout: Duration::from_secs(3),
        deactivate_timeout: Duration::from_secs(1),
        ..ResidentSettings::default()
    }
}

fn service() -> Arc<ResidentService> {
    Arc::new(ResidentService::new(settings(), AppState::default()).unwrap())
}

async fn wait_until(mut predicate: impl FnMut() -> bool, what: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !predicate() {
        assert!(tokio::time::Instant::now() < deadline, "{what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

struct Untimed;
impl Untimed {
    fn on_handle() {}
    async fn on_tick() -> Result<(), Unit> {
        Ok(())
    }
}
trivial_resident!(
    Untimed,
    40_810,
    "kxed.resident.tests.tick-untimed",
    Duration::ZERO,
    Duration::ZERO
);

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_zero_tick_interval_never_calls_tick() {
    let service = service();
    let room = service.of::<Untimed>(ResidentId::new("room-1").unwrap());
    assert_eq!(room.call(Unit).await, Ok(Unit));
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(service.metrics_snapshot().tick_total, 0);
    assert_eq!(service.active(), 1);
}

struct Unbounded;
impl Unbounded {
    fn on_handle() {}
    async fn on_tick() -> Result<(), Unit> {
        Ok(())
    }
}
trivial_resident!(
    Unbounded,
    40_818,
    "kxed.resident.tests.tick-unbounded",
    Duration::from_secs(u64::MAX),
    Duration::from_secs(u64::MAX)
);

/// 超出 `Instant` 表示范围的 idle 与 tick 间隔等价于常驻、永不 tick，不能让 actor panic。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unrepresentable_idle_and_tick_intervals_mean_never() {
    let service = service();
    let room = service.of::<Unbounded>(ResidentId::new("room-1").unwrap());
    assert_eq!(room.call(Unit).await, Ok(Unit));
    assert_eq!(room.call(Unit).await, Ok(Unit));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(service.active(), 1);
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.activate_ok, 1);
    assert_eq!(snapshot.tick_total, 0);
}

struct Ticking;
impl Ticking {
    fn on_handle() {}
    async fn on_tick() -> Result<(), Unit> {
        Ok(())
    }
}
trivial_resident!(
    Ticking,
    40_811,
    "kxed.resident.tests.tick-ticking",
    Duration::ZERO,
    Duration::from_millis(20)
);

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tick_fires_repeatedly_while_the_entity_stays_active() {
    let service = service();
    let room = service.of::<Ticking>(ResidentId::new("room-1").unwrap());
    assert_eq!(room.call(Unit).await, Ok(Unit));
    wait_until(
        || service.metrics_snapshot().tick_total >= 3,
        "tick 没有按间隔重复触发",
    )
    .await;
    assert_eq!(service.metrics_snapshot().tick_error_total, 0);
}

/// tick 与 handle 共用同一个 actor loop，因此绝不会交错：日志里 `handle` 永远
/// 不出现在一对 `tick-start` / `tick-end` 之间。
static SERIAL_LOG: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

struct Serial;
impl Serial {
    fn on_handle() {
        SERIAL_LOG.lock().unwrap().push("handle");
    }
    async fn on_tick() -> Result<(), Unit> {
        SERIAL_LOG.lock().unwrap().push("tick-start");
        tokio::time::sleep(Duration::from_millis(40)).await;
        SERIAL_LOG.lock().unwrap().push("tick-end");
        Ok(())
    }
}
trivial_resident!(
    Serial,
    40_812,
    "kxed.resident.tests.tick-serial",
    Duration::ZERO,
    Duration::from_millis(20)
);

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tick_and_handle_never_run_concurrently() {
    let service = service();
    let room = service.of::<Serial>(ResidentId::new("room-1").unwrap());
    assert_eq!(room.call(Unit).await, Ok(Unit));
    for _ in 0..12 {
        tokio::time::sleep(Duration::from_millis(15)).await;
        assert_eq!(room.call(Unit).await, Ok(Unit));
    }
    let log = SERIAL_LOG.lock().unwrap().clone();
    let mut inside_tick = false;
    for entry in &log {
        match *entry {
            "tick-start" => inside_tick = true,
            "tick-end" => inside_tick = false,
            _ => assert!(!inside_tick, "handle 在一次 tick 执行期间被处理了: {log:?}"),
        }
    }
    assert!(
        log.iter().filter(|entry| **entry == "tick-end").count() >= 2,
        "{log:?}"
    );
    assert!(service.metrics_snapshot().tick_total >= 2);
}

static FAILING_TICKS: AtomicUsize = AtomicUsize::new(0);

struct Failing;
impl Failing {
    fn on_handle() {}
    async fn on_tick() -> Result<(), Unit> {
        FAILING_TICKS.fetch_add(1, Ordering::SeqCst);
        Err(Unit)
    }
}
trivial_resident!(
    Failing,
    40_813,
    "kxed.resident.tests.tick-failing",
    Duration::ZERO,
    Duration::from_millis(20)
);

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failing_tick_only_counts_and_never_deactivates_the_entity() {
    let service = service();
    let room = service.of::<Failing>(ResidentId::new("room-1").unwrap());
    assert_eq!(room.call(Unit).await, Ok(Unit));
    wait_until(
        || service.metrics_snapshot().tick_error_total >= 3,
        "失败的 tick 没有被计数",
    )
    .await;
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.tick_error_total, snapshot.tick_total);
    assert_eq!(snapshot.deactivate_relocated, 0);
    assert_eq!(snapshot.deactivate_stopped, 0);
    assert_eq!(service.active(), 1, "tick 失败不能让实体掉线");
    assert_eq!(room.call(Unit).await, Ok(Unit));
    assert!(FAILING_TICKS.load(Ordering::SeqCst) >= 3);
}

struct Reclaimed;
impl Reclaimed {
    fn on_handle() {}
    async fn on_tick() -> Result<(), Unit> {
        Ok(())
    }
}
trivial_resident!(
    Reclaimed,
    40_814,
    "kxed.resident.tests.tick-reclaimed",
    Duration::from_millis(200),
    Duration::from_millis(20)
);

/// tick 绝不重置空闲计时：空闲判定用循环外的绝对截止点，否则带 tick 的实体
/// 永远不会被回收，`IDLE_TIMEOUT` 对它形同虚设。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_ticking_entity_is_still_reclaimed_when_it_goes_idle() {
    let service = service();
    let room = service.of::<Reclaimed>(ResidentId::new("room-1").unwrap());
    assert_eq!(room.call(Unit).await, Ok(Unit));
    wait_until(|| service.active() == 0, "带 tick 的实体没有被空闲回收").await;
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.deactivate_idle, 1);
    assert!(snapshot.tick_total >= 3, "{snapshot:?}");
}

struct Yielded;
impl Yielded {
    fn on_handle() {}
    async fn on_tick() -> Result<(), Unit> {
        Ok(())
    }
}
trivial_resident!(
    Yielded,
    40_815,
    "kxed.resident.tests.tick-yielded",
    Duration::ZERO,
    Duration::from_millis(20)
);

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_tick_runs_after_the_relocate_signal() {
    let local = NodeId(1);
    let (service, placement) =
        ResidentService::for_clustered_test(settings(), AppState::default(), local);
    let service = Arc::new(service);
    placement.publish_single(local, local);
    let id = ResidentId::new("room-1").unwrap();
    assert_eq!(service.of::<Yielded>(id.clone()).call(Unit).await, Ok(Unit));
    wait_until(
        || service.metrics_snapshot().tick_total >= 2,
        "tick 没有开始触发",
    )
    .await;

    placement.publish_single(local, NodeId(2));
    assert!(matches!(
        service.route::<Yielded>(&id, 0),
        Ok(RouteTarget::Foreign(_))
    ));
    wait_until(|| service.active() == 0, "让出信号没有让实例退出").await;
    let after_yield = service.metrics_snapshot().tick_total;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(service.metrics_snapshot().tick_total, after_yield);
    assert_eq!(service.metrics_snapshot().deactivate_relocated, 1);
}
