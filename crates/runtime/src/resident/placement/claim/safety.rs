//! 握手拿不到应答也能成立的那部分安全性：只靠等待覆盖握手目标集之外的前任。

use super::{stamp_of, ClaimStamp, PlacementState};
use std::time::Duration;
use tokio::time::Instant;

/// 不经握手的结论最早何时成立：本进程从未见过的前任从 `ready_at()` 起算，被 `left_at` 环挤掉的前任从 [`super::PlacementView::overflow_anchor`] 起算，两者取较晚者再加 `span`。
/// `None` 表示溢出还没有被健康视图确认，此刻不存在安全时刻。
pub(in crate::resident::placement) fn quiet_until(
    placement: &PlacementState,
    span: Duration,
) -> Option<Instant> {
    let anchor = placement.view().overflow_anchor(placement.ready_at())?;
    Some(anchor + span)
}

/// 等到 [`quiet_until`]。锚点会在等待期间因为租约失效恢复被推后，所以每次醒来都要重新求值；代次一变或溢出失去健康确认，这次门控的前提就已经作废，返回 false 让调用方放弃。
pub(super) async fn wait_quiet(
    placement: &PlacementState,
    stamp: ClaimStamp,
    span: Duration,
) -> bool {
    loop {
        if stamp_of(placement) != stamp {
            return false;
        }
        let Some(target) = quiet_until(placement, span) else {
            return false;
        };
        if Instant::now() >= target {
            return true;
        }
        tokio::time::sleep_until(target).await;
    }
}
