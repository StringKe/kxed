//! 放置视图与 admit() 的黑盒合同（设计 §4）：候选集确定性经 `kxed_fabric` 公
//! 开纯函数验证；degraded「拒新不杀旧」经真实运行的 `ResidentPlugin` +
//! `FabricHandle` 验证。`verified_epoch` 记忆化/视图切换失效/租约过期见 `src/placement/tests.rs` 的白盒 `pause`/`advance` 测试，同一份 `admit_*`。

use kxed_core::plugin::PluginManager;
use kxed_fabric::placement::{hrw_winner, key_digest, view_digest};
use kxed_fabric::{CountingHandler, FabricHandle, NodeId};
use kxed_resident::{
    Resident, ResidentCallError, ResidentCallRetry, ResidentCtx, ResidentFuture, ResidentId,
    ResidentPlugin, ResidentService, ResidentSettings,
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
    const NAMESPACE: &'static str = "kxed.resident.tests.placement-counter";
    const KIND: u16 = 40_300;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 256;
    const MAX_ENCODED_REPLY_BYTES: usize = 256;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Error>> {
        Box::pin(async { Ok(Counter { count: 0 }) })
    }

    fn handle<'a>(
        &'a mut self,
        call: Call,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Reply, Error>> {
        Box::pin(async move {
            match call {
                Call::Increment => {
                    self.count += 1;
                    Ok(Reply::Count(self.count))
                }
            }
        })
    }
}

// 单个声明落进 inventory，触发 `ResidentPlugin::start` 的完整放置路径（含
// watch loop）；不经宏，本文件的本地调用全部走 `service.of::<Counter>`
// 泛型分发，`erased` 字段只在有远端入站帧时才被 `service/inbound.rs` 用到。
inventory::submit! {
    kxed_resident::ResidentDecl {
        kind: Counter::KIND,
        namespace: Counter::NAMESPACE,
        type_path: concat!(module_path!(), "::Counter"),
        version: Counter::VERSION,
        max_call_bytes: Counter::MAX_ENCODED_CALL_BYTES,
        max_reply_bytes: Counter::MAX_ENCODED_REPLY_BYTES,
        idle_timeout: Counter::IDLE_TIMEOUT,
        erased: kxed_resident::erased_resident::<Counter>,
    }
}

fn node(id: u128) -> NodeId {
    NodeId(id)
}

#[test]
fn view_digest_and_hrw_are_order_independent_and_generation_aware() {
    let ascending = [(node(1), 1), (node(2), 1), (node(3), 1)];
    let shuffled = [(node(3), 1), (node(1), 1), (node(2), 1)];
    assert_eq!(view_digest(&ascending), view_digest(&shuffled));
    let key = key_digest("kxed.resident.tests.placement", "room-1");
    let ascending_nodes: Vec<NodeId> = ascending.iter().map(|(node, _)| *node).collect();
    let shuffled_nodes: Vec<NodeId> = shuffled.iter().map(|(node, _)| *node).collect();
    assert_eq!(
        hrw_winner(key, &ascending_nodes),
        hrw_winner(key, &shuffled_nodes)
    );

    let restarted = [(node(1), 2), (node(2), 1), (node(3), 1)];
    assert_ne!(view_digest(&ascending), view_digest(&restarted));
    let restarted_nodes: Vec<NodeId> = restarted.iter().map(|(node, _)| *node).collect();
    assert_eq!(
        hrw_winner(key, &ascending_nodes),
        hrw_winner(key, &restarted_nodes)
    );
}

fn fast_placement_settings() -> ResidentSettings {
    ResidentSettings {
        placement_lease_tick: Duration::from_millis(50),
        placement_lease_ttl: Duration::from_millis(200),
        // 关掉框架重试：这些用例数的是准入判定本身，不是判定乘以重试次数。
        call_retry: ResidentCallRetry {
            attempts: 1,
            ..ResidentCallRetry::default()
        },
        ..ResidentSettings::default()
    }
}

#[tokio::test]
async fn degraded_rejects_new_activation_but_preserves_existing_state() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    // 在 boot 之前打开 hosting：watch loop 的第一次 tick 在 `ctx.spawn` 的首
    // 次 poll 里同步跑完，`manager.boot()` 返回时这次 tick 已经发生过。
    fabric.set_resident_hosting(true);
    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    manager
        .register(ResidentPlugin::new(fast_placement_settings()))
        .unwrap();
    manager.boot().await.unwrap();
    let service = manager.app_state().require::<ResidentService>().unwrap();

    assert!(!service.placement_metrics_snapshot().degraded);
    let counter = service.of::<Counter>(ResidentId::new("room-1").unwrap());
    assert_eq!(counter.call(Call::Increment).await, Ok(Reply::Count(1)));
    assert_eq!(service.active(), 1);
    assert_eq!(service.metrics_snapshot().activate_ok, 1);

    // 关闭 hosting：候选集变空，下一次 tick 之后视图 degraded。
    fabric.set_resident_hosting(false);
    wait_until(
        || service.placement_metrics_snapshot().degraded,
        Duration::from_secs(2),
        "placement degraded",
    )
    .await;
    assert_eq!(service.placement_metrics_snapshot().candidates, 0);

    // 新的冷激活被拒绝，且计入 activate_reject_total{reason="degraded"}。
    let other = service.of::<Counter>(ResidentId::new("room-2").unwrap());
    assert_eq!(
        other.call(Call::Increment).await,
        Err(ResidentCallError::Unavailable)
    );
    assert_eq!(service.metrics_snapshot().activate_reject_degraded, 1);

    // 已有的 room-1 没有被差分 pass 主动杀死：仍然计入 active，从未被标记
    // Relocated 停用。
    assert_eq!(service.active(), 1);
    assert_eq!(service.metrics_snapshot().deactivate_relocated, 0);

    // 视图恢复后，room-1 的调用重新成功，并且计数从 1 延续到 2——证明它是
    // 同一个内存中的 actor，没有经历过一次 deactivate/reactivate。
    fabric.set_resident_hosting(true);
    wait_until(
        || !service.placement_metrics_snapshot().degraded,
        Duration::from_secs(2),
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
