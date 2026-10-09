//! `residents.idle_timeout` 的消费合同：`#[resident]` 省略 `idle` 的声明把
//! `IDLE_TIMEOUT` 写成 `IDLE_TIMEOUT_UNSET`，运行期改用进程级配置；写了 `idle`
//! 的声明不受该配置影响。本文件不提交任何 `ResidentDecl`。

use kxed_core::plugin::AppState;
use kxed_resident::{
    DeactivateReason, Resident, ResidentCtx, ResidentId, ResidentService, ResidentSettings,
    IDLE_TIMEOUT_UNSET,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use crate::support::wait_until;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Unit;

/// 按 `NAMESPACE/id` 记录生命周期：全局计数分不清被回收的是被测实体还是见证实体。
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
struct Lifecycle {
    activated: usize,
    idle_deactivated: usize,
}

static LIFECYCLES: LazyLock<Mutex<HashMap<String, Lifecycle>>> = LazyLock::new(Default::default);

fn record(key: &str, update: impl FnOnce(&mut Lifecycle)) {
    update(
        LIFECYCLES
            .lock()
            .unwrap()
            .entry(key.to_owned())
            .or_default(),
    );
}

fn lifecycle<R: Resident>(id: &str) -> Lifecycle {
    let key = format!("{}/{id}", R::NAMESPACE);
    LIFECYCLES
        .lock()
        .unwrap()
        .get(&key)
        .copied()
        .unwrap_or_default()
}

fn on_activate(ctx: &ResidentCtx) -> String {
    let key = format!("{}/{}", ctx.namespace(), ctx.id().as_str());
    record(&key, |life| life.activated += 1);
    key
}

fn on_deactivate(key: &str, reason: DeactivateReason) {
    if matches!(reason, DeactivateReason::Idle) {
        record(key, |life| life.idle_deactivated += 1);
    }
}

/// 等价于 `#[resident(...)]` 省略 `idle` 的展开结果。
struct Unset(String);

impl Resident for Unset {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.idle-unset";
    const KEY: u64 = 40_600;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = IDLE_TIMEOUT_UNSET;

    async fn activate(ctx: &ResidentCtx) -> Result<Self, Unit> {
        Ok(Unset(on_activate(ctx)))
    }

    async fn handle(&mut self, _call: Unit, _ctx: &ResidentCtx) -> Result<Unit, Unit> {
        Ok(Unit)
    }

    async fn deactivate(&mut self, reason: DeactivateReason) {
        on_deactivate(&self.0, reason);
    }
}

/// 等价于 `#[resident(idle = "0")]`：常驻，不随进程级配置回收。
struct Resident0(String);

impl Resident for Resident0 {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.idle-declared";
    const KEY: u64 = 40_601;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(ctx: &ResidentCtx) -> Result<Self, Unit> {
        Ok(Resident0(on_activate(ctx)))
    }

    async fn handle(&mut self, _call: Unit, _ctx: &ResidentCtx) -> Result<Unit, Unit> {
        Ok(Unit)
    }

    async fn deactivate(&mut self, reason: DeactivateReason) {
        on_deactivate(&self.0, reason);
    }
}

/// 等价于 `#[resident(idle = "50ms")]`。它被回收说明 50ms 窗口已经过去，作为否定断言的因果见证。
struct Resident50(String);

impl Resident for Resident50 {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.idle-witness";
    const KEY: u64 = 40_602;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::from_millis(50);

    async fn activate(ctx: &ResidentCtx) -> Result<Self, Unit> {
        Ok(Resident50(on_activate(ctx)))
    }

    async fn handle(&mut self, _call: Unit, _ctx: &ResidentCtx) -> Result<Unit, Unit> {
        Ok(Unit)
    }

    async fn deactivate(&mut self, reason: DeactivateReason) {
        on_deactivate(&self.0, reason);
    }
}

fn service(idle_timeout: Duration) -> Arc<ResidentService> {
    Arc::new(
        ResidentService::new(
            ResidentSettings {
                idle_timeout,
                ..ResidentSettings::default()
            },
            AppState::default(),
        )
        .unwrap(),
    )
}

async fn touch<R: Resident<Call = Unit, Reply = Unit, Error = Unit>>(
    service: &Arc<ResidentService>,
    id: &str,
) {
    service
        .of::<R>(ResidentId::new(id).unwrap())
        .call(Unit)
        .await
        .unwrap();
}

/// 见证实体按身份被空闲回收后，被测实体必须从未被空闲回收；再调用一次也不触发重新激活。
async fn assert_stays_resident<Subject, Witness>(
    service: &Arc<ResidentService>,
    subject: &str,
    witness: &str,
) where
    Subject: Resident<Call = Unit, Reply = Unit, Error = Unit>,
    Witness: Resident<Call = Unit, Reply = Unit, Error = Unit>,
{
    touch::<Subject>(service, subject).await;
    touch::<Witness>(service, witness).await;

    // 钩子、指标与表项移除依次发生，三者都等到，后面的计数断言才不与回收竞争。
    let witness_reclaimed = || {
        lifecycle::<Witness>(witness).idle_deactivated == 1
            && service.metrics_snapshot().deactivate_idle >= 1
            && service.active() <= 1
    };
    wait_until(witness_reclaimed, "witness idle deactivation").await;
    assert_eq!(
        lifecycle::<Subject>(subject).idle_deactivated,
        0,
        "被测实体不能被空闲回收"
    );
    assert_eq!(service.active(), 1);
    assert_eq!(service.metrics_snapshot().deactivate_idle, 1);

    touch::<Subject>(service, subject).await;
    let resident = Lifecycle {
        activated: 1,
        idle_deactivated: 0,
    };
    assert_eq!(
        lifecycle::<Subject>(subject),
        resident,
        "第二次调用复用同一次激活"
    );
}

#[tokio::test]
async fn an_undeclared_idle_timeout_falls_back_to_the_process_setting() {
    let service = service(Duration::from_millis(80));
    touch::<Unset>(&service, "fallback-room").await;
    assert_eq!(service.active(), 1);

    wait_until(|| service.active() == 0, "idle deactivation").await;
    assert_eq!(service.metrics_snapshot().deactivate_idle, 1);
    let expected = Lifecycle {
        activated: 1,
        idle_deactivated: 1,
    };
    assert_eq!(lifecycle::<Unset>("fallback-room"), expected);
}

/// 复现「0 被当成立即回收」的回归形状：被测实体 1ms 后回收，见证实体还要再活 50ms。
/// 只看全局计数时这段窗口恰好满足 `deactivate_idle == 1 && active == 1`，按身份判定必须失败。
#[tokio::test]
#[should_panic(expected = "被测实体不能被空闲回收")]
async fn the_resident_check_rejects_a_subject_reclaimed_before_the_witness() {
    let service = service(Duration::from_millis(1));
    assert_stays_resident::<Unset, Resident50>(&service, "early-room", "early-witness").await;
}

#[tokio::test]
async fn a_zero_process_setting_keeps_undeclared_entities_resident() {
    let service = service(Duration::ZERO);
    assert_stays_resident::<Unset, Resident50>(&service, "zero-room", "zero-witness").await;
}

#[tokio::test]
async fn a_declared_idle_timeout_wins_over_the_process_setting() {
    let service = service(Duration::from_millis(50));
    assert_stays_resident::<Resident0, Unset>(&service, "declared-room", "declared-witness").await;
}
