//! `residents.idle_timeout` 的消费合同：`#[resident]` 省略 `idle` 的声明把
//! `IDLE_TIMEOUT` 写成 `IDLE_TIMEOUT_UNSET`，运行期改用进程级配置；写了 `idle`
//! 的声明不受该配置影响。本文件不提交任何 `ResidentDecl`。

use kxed_core::plugin::AppState;
use kxed_resident::{
    Resident, ResidentCtx, ResidentId, ResidentService, ResidentSettings, IDLE_TIMEOUT_UNSET,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;

use crate::support::wait_until;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Unit;

/// 等价于 `#[resident(...)]` 省略 `idle` 的展开结果。
struct Unset;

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

    async fn activate(_ctx: &ResidentCtx) -> Result<Self, Unit> {
        Ok(Unset)
    }

    async fn handle(&mut self, _call: Unit, _ctx: &ResidentCtx) -> Result<Unit, Unit> {
        Ok(Unit)
    }
}

/// 等价于 `#[resident(idle = "0")]`：常驻，不随进程级配置回收。
struct Resident0;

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

    async fn activate(_ctx: &ResidentCtx) -> Result<Self, Unit> {
        Ok(Resident0)
    }

    async fn handle(&mut self, _call: Unit, _ctx: &ResidentCtx) -> Result<Unit, Unit> {
        Ok(Unit)
    }
}

/// 等价于 `#[resident(idle = "50ms")]`。它被回收说明 50ms 窗口已经过去，作为否定断言的因果见证。
struct Resident50;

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

    async fn activate(_ctx: &ResidentCtx) -> Result<Self, Unit> {
        Ok(Resident50)
    }

    async fn handle(&mut self, _call: Unit, _ctx: &ResidentCtx) -> Result<Unit, Unit> {
        Ok(Unit)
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

#[tokio::test]
async fn an_undeclared_idle_timeout_falls_back_to_the_process_setting() {
    let service = service(Duration::from_millis(80));
    service
        .of::<Unset>(ResidentId::new("room-1").unwrap())
        .call(Unit)
        .await
        .unwrap();
    assert_eq!(service.active(), 1);

    wait_until(|| service.active() == 0, "idle deactivation").await;
    assert_eq!(service.metrics_snapshot().deactivate_idle, 1);
}

#[tokio::test]
async fn a_zero_process_setting_keeps_undeclared_entities_resident() {
    let service = service(Duration::ZERO);
    service
        .of::<Unset>(ResidentId::new("room-1").unwrap())
        .call(Unit)
        .await
        .unwrap();
    service
        .of::<Resident50>(ResidentId::new("witness").unwrap())
        .call(Unit)
        .await
        .unwrap();

    wait_until(
        || service.metrics_snapshot().deactivate_idle == 1 && service.active() == 1,
        "witness idle deactivation",
    )
    .await;
    assert_eq!(service.active(), 1);
    assert_eq!(service.metrics_snapshot().deactivate_idle, 1);
}

#[tokio::test]
async fn a_declared_idle_timeout_wins_over_the_process_setting() {
    let service = service(Duration::from_millis(50));
    service
        .of::<Resident0>(ResidentId::new("room-1").unwrap())
        .call(Unit)
        .await
        .unwrap();
    service
        .of::<Unset>(ResidentId::new("witness").unwrap())
        .call(Unit)
        .await
        .unwrap();

    wait_until(
        || service.metrics_snapshot().deactivate_idle == 1 && service.active() == 1,
        "witness idle deactivation",
    )
    .await;
    assert_eq!(service.active(), 1);
    assert_eq!(service.metrics_snapshot().deactivate_idle, 1);
}
