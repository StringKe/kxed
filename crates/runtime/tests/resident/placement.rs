//! 放置视图降级与恢复的端到端测试：降级期间拒绝新的冷激活，同时保留已激活实体的内存状态。

use kxed_core::plugin::PluginManager;
use kxed_runtime::fabric::{CountingHandler, FabricHandle};
use kxed_runtime::resident::{
    Resident, ResidentCallError, ResidentCallRetry, ResidentCtx, ResidentId, ResidentPlugin,
    ResidentService, ResidentSettings,
};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use support::wait_until;

mod support;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
enum Call {
    Increment,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
enum Reply {
    Count(u64),
}

type Error = String;

struct Counter {
    count: u64,
}

impl Resident for Counter {
    type Call = Call;
    type Reply = Reply;
    type Error = Error;
    const NAME: &'static str = "kxed.resident.tests.placement-counter";
    const KEY: u64 = 40_300;
    const MAX_ENCODED_CALL_BYTES: usize = 256;
    const MAX_ENCODED_REPLY_BYTES: usize = 256;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(_ctx: &ResidentCtx) -> Result<Self, Error> {
        Ok(Counter { count: 0 })
    }

    async fn handle(&mut self, call: Call, _ctx: &ResidentCtx) -> Result<Reply, Error> {
        match call {
            Call::Increment => {
                self.count += 1;
                Ok(Reply::Count(self.count))
            }
        }
    }
}

// 提交实体注册项以激活 `ResidentPlugin::start` 的完整放置监控循环；本地调用经泛型入口分发。
inventory::submit! {
    kxed_runtime::resident::ResidentRegistration {
        key: Counter::KEY,
        name: Counter::NAME,
        type_path: concat!(module_path!(), "::Counter"),
        max_call_bytes: Counter::MAX_ENCODED_CALL_BYTES,
        max_reply_bytes: Counter::MAX_ENCODED_REPLY_BYTES,
        idle_timeout: Counter::IDLE_TIMEOUT,
        erased: kxed_runtime::resident::erased_resident::<Counter>,
    }
}

fn fast_placement_settings() -> ResidentSettings {
    ResidentSettings {
        placement_lease_renew_interval: Duration::from_millis(50),
        placement_lease_duration: Duration::from_millis(200),
        // 关掉框架重试：这些用例数的是准入判定本身，不是判定乘以重试次数。
        call_retry: ResidentCallRetry {
            max_attempts: 1,
            ..ResidentCallRetry::default()
        },
        ..ResidentSettings::default()
    }
}

#[tokio::test]
async fn degraded_rejects_new_activation_but_preserves_existing_state() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    // 启动前先开启托管声明，使 `boot()` 期间首次同步执行的监控 tick 即可算得健康视图。
    fabric.set_resident_hosting(true);
    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    manager
        .register(ResidentPlugin::new(fast_placement_settings()))
        .unwrap();
    manager.boot().await.unwrap();
    let service = manager.app_state().require::<ResidentService>().unwrap();

    assert!(!service.placement_metrics_snapshot().degraded);
    let counter = service.resident::<Counter>(ResidentId::new("room-1").unwrap());
    assert_eq!(counter.call(Call::Increment).await, Ok(Reply::Count(1)));
    assert_eq!(service.active(), 1);
    assert_eq!(service.metrics_snapshot().activate_ok, 1);

    // 关闭 hosting：候选集变空，下一次 tick 之后视图 degraded。
    fabric.set_resident_hosting(false);
    wait_until(
        || service.placement_metrics_snapshot().degraded,
        "placement degraded",
    )
    .await;
    assert_eq!(service.placement_metrics_snapshot().candidates, 0);

    // 新的冷激活被拒绝，且计入 activate_reject_total{reason="degraded"}。
    let other = service.resident::<Counter>(ResidentId::new("room-2").unwrap());
    assert_eq!(
        other.call(Call::Increment).await,
        Err(ResidentCallError::Unavailable)
    );
    assert_eq!(service.metrics_snapshot().activate_reject_degraded, 1);

    // 已激活的 `room-1` 在短暂降级期间保持活跃，不会被标记为 `Relocated` 停用。
    assert_eq!(service.active(), 1);
    assert_eq!(service.metrics_snapshot().deactivate_relocated, 0);

    // 视图恢复健康后，`room-1` 的计数延续至 2，验证其为同一内存实例且未经历停用重建。
    fabric.set_resident_hosting(true);
    wait_until(
        || !service.placement_metrics_snapshot().degraded,
        "placement recovered",
    )
    .await;
    assert_eq!(counter.call(Call::Increment).await, Ok(Reply::Count(2)));
    assert_eq!(service.metrics_snapshot().activate_ok, 1);

    manager.begin_shutdown();
    manager.shutdown().await.unwrap();
    fabric.shutdown().await;
}

#[test]
fn idle_metrics_report_primed_so_the_never_primed_alert_stays_quiet() {
    let rendered = ResidentService::idle_metrics();
    assert!(
        rendered
            .lines()
            .any(|line| line == "kxed_placement_primed 1"),
        "{rendered}"
    );
}
