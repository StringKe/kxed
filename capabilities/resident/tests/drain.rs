//! `begin_drain` 的合同：停止接纳新的冷激活，但已激活实体继续服务、继续可
//! 写。停用全部实体是随后 `drain` 的事，两步之间业务还能把最后一批调用做完。

use kxed_core::plugin::AppState;
use kxed_resident::{
    Resident, ResidentCallError, ResidentCallRetry, ResidentCtx, ResidentFuture, ResidentId,
    ResidentService, ResidentSettings,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Increment;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Count(u64);

struct Counter {
    count: u64,
}

impl Resident for Counter {
    type Call = Increment;
    type Reply = Count;
    type Error = Count;
    const NAMESPACE: &'static str = "kxed.resident.tests.drain-counter";
    const KIND: u16 = 41_300;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Count>> {
        Box::pin(async { Ok(Counter { count: 0 }) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Increment,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Count, Count>> {
        Box::pin(async move {
            self.count += 1;
            Ok(Count(self.count))
        })
    }
}

fn settings() -> ResidentSettings {
    ResidentSettings {
        // 关掉框架重试：这条用例要数的是准入判定本身，不是判定乘以重试次数。
        call_retry: ResidentCallRetry {
            attempts: 1,
            ..ResidentCallRetry::default()
        },
        ..ResidentSettings::default()
    }
}

async fn wait_until(mut predicate: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !predicate() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "condition never held"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn begin_drain_stops_cold_activation_while_active_entities_keep_serving() {
    let service = Arc::new(ResidentService::new(settings(), AppState::default()));
    let warm = service.of::<Counter>(ResidentId::new("room-warm").unwrap());
    assert_eq!(warm.call(Increment).await, Ok(Count(1)));

    service.begin_drain();

    let cold = service.of::<Counter>(ResidentId::new("room-cold").unwrap());
    assert_eq!(
        cold.call(Increment).await,
        Err(ResidentCallError::Unavailable),
        "begin_drain 之后不再接纳新的冷激活"
    );
    assert_eq!(service.active(), 1);
    assert_eq!(service.metrics_snapshot().activate_ok, 1);

    // 已激活实体继续服务，且是同一个内存实例：计数从 1 延续到 2。
    assert_eq!(warm.call(Increment).await, Ok(Count(2)));
    assert_eq!(service.metrics_snapshot().activate_ok, 1);

    // 停用全部实体是 `drain` 的事，不是 `begin_drain` 的。
    service.drain();
    wait_until(|| service.active() == 0).await;
    assert_eq!(service.metrics_snapshot().deactivate_shutdown, 1);
}
