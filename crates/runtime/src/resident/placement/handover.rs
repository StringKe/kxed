//! 停机交接：`drain` 撤销托管声明后本进程继续驻留集群直至全体候选对端更新视图，使接任者的释放询问收到 `Released` 或 `Absent` 而非退化为 `lease_wait`。

use super::claim::departed_hold;
use crate::fabric::FabricHandle;
use crate::resident::settings::ResidentSettings;
use std::time::Duration;
use tokio::time::Instant;

const ADOPTION_POLL: Duration = Duration::from_millis(20);

/// 等待全体候选对端采纳移除本机后的视图并留出释放握手窗口；预算耗尽返回 `false`，等待上限不超过 [`departed_hold`]（超出后接任者无需等待本机应答）。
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
