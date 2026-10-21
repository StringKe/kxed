//! 停机交接：drain 撤销 hosting 之后本进程继续留在集群里，直到每个 Resident 候选对端的视图都摘掉本机，
//! 接任者由此发出的 release 询问仍由本进程答 `Released` 或 `Absent`，而不是撞上已关闭的 Fabric 退化成 `lease_wait`。

use super::claim::departed_hold;
use crate::settings::ResidentSettings;
use kxed_fabric::FabricHandle;
use std::time::Duration;
use tokio::time::Instant;

const ADOPTION_POLL: Duration = Duration::from_millis(20);

/// 返回 false 表示预算内仍有对端没有采纳不含本机的视图，或采纳后的停留被截短。等待以 [`departed_hold`] 为上限：超过它接任者不再需要本机应答。
/// 采纳之后再留两个 `placement_lease_renew_interval` 加一个 `release_timeout`：接任者要先在下一次 tick 发布新视图，路由才会发起握手。
pub(crate) async fn await_successors(
    fabric: &FabricHandle,
    settings: &ResidentSettings,
    budget: Duration,
) -> bool {
    let deadline = Instant::now() + budget.min(departed_hold(settings));
    loop {
        let (adopted, peers) = fabric.resident_peers_adopted();
        if peers == 0 {
            return true;
        }
        if adopted == peers {
            break;
        }
        if Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(ADOPTION_POLL).await;
    }
    let linger = settings
        .placement_lease_renew_interval
        .saturating_mul(2)
        .saturating_add(settings.placement_release_timeout);
    let linger_end = Instant::now() + linger;
    tokio::time::sleep_until(linger_end.min(deadline)).await;
    linger_end <= deadline
}
