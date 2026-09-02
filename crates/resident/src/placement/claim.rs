//! 接管门控（设计 §5.2）：`Absent -> Claiming` 必须过的唯一闸门，是「不产
//! 生双 owner」的全部来源。`route()` 同步非阻塞：[`can_skip_probe`] 命中
//! 时零 RTT 直接激活，未命中时门控转入后台 [`run_handshake`] 独立推进。

use super::{ClaimOutcome, PlacementState, PlacementView};
use crate::settings::ResidentSettings;
use crate::table::{ResidentKey, ResidentTable};
use crate::wire::{self, ResidentReleaseFrame, ResidentReleaseReply};
use kxed_fabric::placement::hrw_winner;
use kxed_fabric::{AskErr, Dest, FabricHandle, NodeId, KIND_RESIDENT_RELEASE};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

/// 单个前任 ask 之间的退避；只影响重试节奏，不影响正确性——正确性完全
/// 来自「绝不把未明确清除的前任当成已清除」。
const RETRY_BACKOFF: Duration = Duration::from_millis(120);

/// 步骤 1（设计 §5.2）：是否可以跳过探测直接激活。命中时顺带记录
/// `kxed_placement_claim_total{outcome="skipped"}`——这是唯一在「要不要发
/// 起门控」之前就完成的记账，其余 outcome 全部来自真实握手往返或超时。
pub(crate) fn can_skip_probe(
    placement: &PlacementState,
    settings: &ResidentSettings,
    now: Instant,
) -> bool {
    let view = placement.view();
    let local = view.local();
    let without_local = view.nodes().iter().filter(|&&node| node != local).count();
    let stable_since = view.since().max(placement.ready_at());
    let stable_enough =
        now >= stable_since + settings.placement_lease_ttl + settings.placement_claim_grace;
    let skip = without_local == 0 || stable_enough;
    if skip {
        placement.metrics().record_claim(ClaimOutcome::Skipped);
    }
    skip
}

/// 步骤 2：推导前任集合（设计 §5.2）。第一项覆盖 leave 与快速抖动，第二
/// 项（当前视图去掉本机）覆盖 join——本机刚上线，在任者是「假如没有我」
/// 的赢家。去重、剔除本机；找不到任何赢家（空候选集）的历史快照直接跳过。
fn predecessors(view: &PlacementView, digest: &[u8; 16], local: NodeId) -> Vec<NodeId> {
    let mut raw: Vec<NodeId> = view
        .recent_candidates()
        .filter_map(|nodes| hrw_winner(*digest, nodes))
        .collect();
    let without_local: Vec<NodeId> = view
        .nodes()
        .iter()
        .copied()
        .filter(|&n| n != local)
        .collect();
    raw.extend(hrw_winner(*digest, &without_local));

    let mut found = Vec::with_capacity(raw.len());
    for node in raw {
        if node != local && !found.contains(&node) {
            found.push(node);
        }
    }
    found
}

/// 后台握手任务体（设计 §5.2 步骤 3-4）：并发解析每一个前任，全部清除后
/// 把 `key` 标记为 `Cleared`；任一前任在整体 deadline 内未清除则放弃这次
/// 门控——`route()` 的下一次冷激活会重新发起一轮全新的门控。
pub(crate) async fn run_handshake(
    fabric: FabricHandle,
    placement: Arc<PlacementState>,
    table: Arc<ResidentTable>,
    key: ResidentKey,
    digest: [u8; 16],
    settings: ResidentSettings,
) {
    let view = placement.view();
    let local = view.local();
    let targets = predecessors(&view, &digest, local);
    let deadline = Instant::now() + settings.placement_lease_ttl + settings.placement_claim_grace;
    let resolutions = futures_util::future::join_all(targets.into_iter().map(|predecessor| {
        resolve_predecessor(&fabric, &placement, &key, predecessor, deadline, &settings)
    }))
    .await;
    if resolutions.into_iter().all(|cleared| cleared) {
        table.claim_mark_cleared(&key);
    } else {
        placement.metrics().record_claim(ClaimOutcome::Timeout);
        table.claim_abandon(&key);
    }
}

/// 单个前任的释放解析：明确回复直接决定结局；只有传输层错误（联系不上）
/// 才允许退化成「等待对方租约必然过期」，且仅当我们知道它何时离开视图
/// （`left_at` 非空）——否则只能反复重试同一个 ask（设计 §5.2 表格）。
async fn resolve_predecessor(
    fabric: &FabricHandle,
    placement: &Arc<PlacementState>,
    key: &ResidentKey,
    predecessor: NodeId,
    deadline: Instant,
    settings: &ResidentSettings,
) -> bool {
    loop {
        let now = Instant::now();
        if now >= deadline {
            return false;
        }
        let remaining = deadline
            .saturating_duration_since(now)
            .min(settings.placement_release_timeout);
        match ask_release(fabric, predecessor, key, remaining).await {
            ReleaseAskOutcome::Cleared(outcome) => {
                placement.metrics().record_claim(outcome);
                return true;
            }
            // 对方明确回复仍是 owner 或正在排空：它是活的，只能退避重
            // 试，绝不允许退化到「等租约过期」——那条快路径专属于「联系
            // 不上」的场景，混用会把有界双写变成无界双写。
            ReleaseAskOutcome::Retry => {
                placement.metrics().record_claim(ClaimOutcome::Retained);
                sleep_bounded(deadline, RETRY_BACKOFF).await;
            }
            ReleaseAskOutcome::Unreachable => {
                let Some(left_at) = placement.view().left_at(predecessor) else {
                    // 它还在视图里，只能重试同一个 ask，不能假装它租约会
                    // 过期。
                    sleep_bounded(deadline, RETRY_BACKOFF).await;
                    continue;
                };
                let safe_at =
                    left_at + settings.placement_lease_ttl + settings.placement_claim_grace;
                if Instant::now() >= safe_at {
                    placement.metrics().record_claim(ClaimOutcome::LeaseWait);
                    return true;
                }
                sleep_bounded(deadline, safe_at.saturating_duration_since(Instant::now())).await;
            }
        }
    }
}

async fn sleep_bounded(deadline: Instant, wanted: Duration) {
    let bounded = wanted.min(deadline.saturating_duration_since(Instant::now()));
    if !bounded.is_zero() {
        tokio::time::sleep(bounded).await;
    }
}

enum ReleaseAskOutcome {
    Cleared(ClaimOutcome),
    Retry,
    Unreachable,
}

async fn ask_release(
    fabric: &FabricHandle,
    predecessor: NodeId,
    key: &ResidentKey,
    deadline: Duration,
) -> ReleaseAskOutcome {
    let frame = ResidentReleaseFrame {
        kind: key.kind,
        id: key.id.clone(),
    };
    let Ok(payload) = wire::encode_bounded(&frame, wire::MAX_PAYLOAD) else {
        return ReleaseAskOutcome::Unreachable;
    };
    match fabric
        .ask(
            Dest::Node(predecessor),
            KIND_RESIDENT_RELEASE,
            payload,
            deadline,
        )
        .await
    {
        Ok(bytes) => match wire::decode_bounded::<ResidentReleaseReply>(&bytes) {
            Ok(ResidentReleaseReply::Released) => {
                ReleaseAskOutcome::Cleared(ClaimOutcome::Released)
            }
            Ok(ResidentReleaseReply::Absent) => ReleaseAskOutcome::Cleared(ClaimOutcome::Absent),
            Ok(ResidentReleaseReply::Retained | ResidentReleaseReply::Busy) => {
                ReleaseAskOutcome::Retry
            }
            Err(_) => ReleaseAskOutcome::Unreachable,
        },
        // `Overloaded`/`Closed`/`TooLarge`/`Handler(_)` 没有专属分支：它们
        // 与设计表格里点名的四个变体一样，都不能证明对方已经放弃所有权，
        // 一律并入保守的「联系不上」桶。
        Err(AskErr::PeerDead | AskErr::Timeout | AskErr::NoRoute | AskErr::Busy) => {
            ReleaseAskOutcome::Unreachable
        }
        Err(_) => ReleaseAskOutcome::Unreachable,
    }
}

#[cfg(test)]
mod tests;
