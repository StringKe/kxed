//! 对端不可达测试：会话未建立或节点已退出时 `handle` 未执行，本机视图未变期间按 `Unavailable` 退避重试而不消耗重定向预算。

use super::*;
use crate::fabric::FabricHandle;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unreachable_owner_backs_off_without_redirecting_while_the_view_is_unchanged() {
    let fabric = FabricHandle::local_only(Arc::new(Silent)).await;
    let absent = NodeId(fabric.local_id().0 ^ 1);
    let backoff = Duration::from_millis(20);
    let settings = ResidentSettings {
        placement_max_redirects: 3,
        ..retrying_settings(3, Duration::from_secs(2), backoff)
    };
    let service = Arc::new(ResidentService::with_fixed_foreign(
        settings,
        AppState::default(),
        fabric.clone(),
        absent,
    ));
    let counter = service.resident::<Counter>(ResidentId::new("room-1").unwrap());

    let started = tokio::time::Instant::now();
    assert_eq!(
        counter.call(Call::Increment).await,
        Err(ResidentCallError::Unavailable)
    );
    // 两次退避各至少半个基数；零等待重定向的循环会在同一毫秒里连撞十二次。
    assert!(started.elapsed() >= backoff, "{:?}", started.elapsed());
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.redirect_total, 0);
    assert_eq!(snapshot.call_retry_total, 2);
    assert_eq!(snapshot.call_unavailable, 1);
    fabric.shutdown().await;
}
