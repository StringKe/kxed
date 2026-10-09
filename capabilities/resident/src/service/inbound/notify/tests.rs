//! notify 派生任务的预算合同：`dispatch_notify` spawn 之后立刻归还传输层
//! credit，转发与「等 primed」两条路径因此必须自带上限，超出的直接丢弃并计数，
//! 不排队、不无界 spawn。

use super::*;
use crate::settings::ResidentSettings;
use crate::ResidentId;
use kxed_core::plugin::AppState;
use kxed_fabric::{CountingHandler, FabricHandle};
use std::time::Duration;

const KEY: u64 = 40_503;

fn one_task_settings() -> ResidentSettings {
    ResidentSettings {
        // 派生任务预算与握手 key 预算同一口径，压到 1 才能确定性地打满它。
        capacity_instances: 1,
        call_timeout: Duration::from_secs(3),
        ..ResidentSettings::default()
    }
}

fn frame(id: &str) -> ResidentCallFrame {
    ResidentCallFrame {
        kind: KEY,
        version: 1,
        id: ResidentId::new(id).expect("valid id"),
        call: Bytes::from_static(b"\x00"),
        reply_limit: 0,
        hops: 1,
        budget_ms: 0,
    }
}

async fn wait_until(mut predicate: impl FnMut() -> bool, what: &str) {
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    while !predicate() {
        assert!(tokio::time::Instant::now() < deadline, "{what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test]
async fn notify_forwarding_tasks_are_bounded() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let owner = NodeId(4_242);
    let service = Arc::new(ResidentService::with_fixed_foreign(
        one_task_settings(),
        AppState::default(),
        fabric.clone(),
        owner,
    ));

    // 预算空闲：转发落进一条后台任务，许可随任务持有到它结束。
    assert!(settle(&service, NotifyOutcome::Forward(owner), 0, frame("room-1")).is_ok());
    assert_eq!(service.notify_task_budget().available_permits(), 0);
    wait_until(
        || service.notify_task_budget().available_permits() == 1,
        "转发任务没有结束，许可无法归还",
    )
    .await;
    let snapshot = service.metrics_snapshot();
    assert_eq!(
        snapshot.notify_forwarded + snapshot.notify_dropped_forward_failed,
        1
    );
    assert_eq!(snapshot.notify_dropped_capacity, 0);

    // 预算打满：不排队等许可，那会把 at-most-once 投递变成一个无界隐性队列。
    let held = service
        .notify_task_budget()
        .clone()
        .try_acquire_owned()
        .expect("上一条任务已经归还许可");
    let rejected = settle(&service, NotifyOutcome::Forward(owner), 0, frame("room-2"));
    assert_eq!(rejected, Err(Reject::Busy));
    assert_eq!(service.metrics_snapshot().notify_dropped_capacity, 1);

    // 许可归还后同一条路径重新放行：拒绝来自预算而不是别的终局判定。
    std::mem::drop(held);
    assert!(settle(&service, NotifyOutcome::Forward(owner), 0, frame("room-3")).is_ok());
    assert_eq!(service.metrics_snapshot().notify_dropped_capacity, 1);

    service.drain();
    assert!(service.join_actors(Duration::from_secs(5)).await);
    fabric.shutdown().await;
}
