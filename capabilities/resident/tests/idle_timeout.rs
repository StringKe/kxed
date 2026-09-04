//! `residents.idle_timeout` 的消费合同：`#[resident]` 省略 `idle` 的声明把
//! `IDLE_TIMEOUT` 写成 `IDLE_TIMEOUT_UNSET`，运行期改用进程级配置；写了 `idle`
//! 的声明不受该配置影响。本文件不提交任何 `ResidentDecl`。

use kxed_core::plugin::AppState;
use kxed_resident::{
    Resident, ResidentCtx, ResidentFuture, ResidentId, ResidentService, ResidentSettings,
    IDLE_TIMEOUT_UNSET,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Unit;

/// 等价于 `#[resident(...)]` 省略 `idle` 的展开结果。
struct Unset;

impl Resident for Unset {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.idle-unset";
    const KIND: u16 = 40_600;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = IDLE_TIMEOUT_UNSET;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async { Ok(Unset) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async { Ok(Unit) })
    }
}

/// 等价于 `#[resident(idle = "0")]`：常驻，不随进程级配置回收。
struct Resident0;

impl Resident for Resident0 {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.idle-declared";
    const KIND: u16 = 40_601;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async { Ok(Resident0) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async { Ok(Unit) })
    }
}

fn service(idle_timeout: Duration) -> Arc<ResidentService> {
    Arc::new(ResidentService::new(
        ResidentSettings {
            idle_timeout,
            ..ResidentSettings::default()
        },
        AppState::default(),
    ))
}

async fn wait_until(mut predicate: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(2), async {
        while !predicate() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("resident behavior reached its deadline");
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

    wait_until(|| service.active() == 0).await;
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

    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(service.active(), 1);
    assert_eq!(service.metrics_snapshot().deactivate_idle, 0);
}

#[tokio::test]
async fn a_declared_idle_timeout_wins_over_the_process_setting() {
    let service = service(Duration::from_millis(50));
    service
        .of::<Resident0>(ResidentId::new("room-1").unwrap())
        .call(Unit)
        .await
        .unwrap();

    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(service.active(), 1);
    assert_eq!(service.metrics_snapshot().deactivate_idle, 0);
}
