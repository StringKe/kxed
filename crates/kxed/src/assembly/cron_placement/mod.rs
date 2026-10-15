use bytes::Bytes;
use futures_util::StreamExt;
use kxed_fabric::{
    placement, AskError, Dest, FabricHandle, NodeId, KIND_TASK_CRON_ADMIT, KIND_TASK_CRON_CANCEL,
    KIND_TASK_CRON_SEEN_HANDOFF,
};
use kxed_task::{
    CronAnnounceFuture, CronHandoffError, CronHandoffFuture, CronOwnership, CronPlacement,
    CronRound, CronRoundFuture,
};
use std::future::Future;
use std::time::Duration;

/// 串行会把一轮扇出拖成成员数乘以 `control_deadline`，无上限并发又会打满 ask 槽。
const ROUND_FANOUT: usize = 8;

/// facade 私有归属判定：把 cron schedule id 喂给 Fabric 的 HRW，`kxed-task`
/// 全程只看到 [`CronOwnership`]，不认识 `NodeId`。
pub(crate) struct FabricCronPlacement {
    fabric: FabricHandle,
}

impl FabricCronPlacement {
    pub(crate) fn new(fabric: FabricHandle) -> Self {
        Self { fabric }
    }

    /// 投给全部 scheduling 资格成员（不含本机），不按 HRW 收窄、不去掉静默排除的成员，也不受
    /// `placement_agreement` 约束：取消要让每份副本都停，被隔离的副本要计入 unreachable；停摆恢复要能
    /// 分清「没有对端」与「都失联」，quorum 不成立时两者都更需要问出去。
    fn round(&self, kind: u16, payload: Bytes, deadline: Duration) -> CronRoundFuture {
        let local = self.fabric.local_id();
        let targets = self.fabric.with_eligible_task_schedulers(|nodes| {
            nodes
                .iter()
                .copied()
                .filter(|node| *node != local)
                .collect::<Vec<_>>()
        });
        let fabric = self.fabric.clone();
        Box::pin(async move {
            fan_out(targets, deadline, |target, remaining| {
                let fabric = fabric.clone();
                let payload = payload.clone();
                async move {
                    fabric
                        .ask(Dest::Node(target), kind, payload, remaining)
                        .await
                }
            })
            .await
        })
    }
}

/// 整轮共用一个期限：停摆成员多于并发上限时，后一波只拿剩余预算，一轮不会按波次累加成数倍 deadline。
/// 到期仍未发出的成员不再发送，与失败一样计入 unreachable。
async fn fan_out<F, Fut>(targets: Vec<NodeId>, deadline: Duration, ask: F) -> CronRound
where
    F: Fn(NodeId, Duration) -> Fut,
    Fut: Future<Output = Result<Bytes, AskError>>,
{
    let until = tokio::time::Instant::now() + deadline;
    let sent = futures_util::stream::iter(targets)
        .map(|target| {
            let remaining = until.saturating_duration_since(tokio::time::Instant::now());
            let asked = (!remaining.is_zero()).then(|| ask(target, remaining));
            async move {
                match asked {
                    Some(asked) => asked.await,
                    None => Err(AskError::Timeout),
                }
            }
        })
        .buffer_unordered(ROUND_FANOUT)
        .collect::<Vec<_>>()
        .await;
    CronRound {
        unreachable: sent.iter().filter(|result| result.is_err()).count(),
        replies: sent.into_iter().flatten().collect(),
    }
}

impl CronPlacement for FabricCronPlacement {
    /// 与 Resident 放置共用同一条 fail-closed 规则（越限、quorum 持续偏小、视图不一致）：
    /// 本机既不触发也不推进，否则被隔离的进程会与多数派各自触发同一 occurrence。
    fn ownership(&self, schedule: &[u8; 16]) -> CronOwnership {
        let digest = placement::key_digest("kxed.cron", &hex(schedule));
        self.fabric.with_placement_schedulers(|nodes, verdict| {
            if !verdict.holds() {
                return CronOwnership::Unavailable;
            }
            match placement::hrw_winner(digest, nodes) {
                Some(owner) if owner == self.fabric.local_id() => CronOwnership::Owned,
                Some(_) => CronOwnership::Foreign,
                None => CronOwnership::Unavailable,
            }
        })
    }

    /// 与 `ownership` 用同一次 HRW 判定选目标。`kxed-task` 只在 `Owned -> Foreign` 翻转处调用它，
    /// 此时 winner 按定义不是本机；候选集在两次调用之间又变化导致 winner 恰好是本机时，
    /// 当作不可达处理，而不是把 ask 发给自己。
    fn send_seen_handoff(
        &self,
        schedule: &[u8; 16],
        payload: Bytes,
        deadline: Duration,
    ) -> CronHandoffFuture {
        let digest = placement::key_digest("kxed.cron", &hex(schedule));
        let local = self.fabric.local_id();
        let target = self
            .fabric
            .with_placement_schedulers(|nodes, verdict| {
                placement::hrw_winner(digest, nodes).filter(|_| verdict.holds())
            })
            .filter(|owner| *owner != local);
        let fabric = self.fabric.clone();
        Box::pin(async move {
            let Some(target) = target else {
                return Err(CronHandoffError::Unreachable);
            };
            fabric
                .ask(
                    Dest::Node(target),
                    KIND_TASK_CRON_SEEN_HANDOFF,
                    payload,
                    deadline,
                )
                .await
                .map_err(|_: AskError| CronHandoffError::Unreachable)
        })
    }

    /// 退出路径：本机通常还在候选集里且仍是 winner，按常规规则会判成「目标是
    /// 自己」而放弃交接。这里先剔除本机再选 winner，把 seen window 交给接任者。
    fn send_seen_handoff_on_exit(
        &self,
        schedule: &[u8; 16],
        payload: Bytes,
        deadline: Duration,
    ) -> CronHandoffFuture {
        let digest = placement::key_digest("kxed.cron", &hex(schedule));
        let local = self.fabric.local_id();
        let target = self.fabric.with_placement_schedulers(|nodes, _| {
            let successors = nodes
                .iter()
                .copied()
                .filter(|node| *node != local)
                .collect::<Vec<_>>();
            placement::hrw_winner(digest, &successors)
        });
        let fabric = self.fabric.clone();
        Box::pin(async move {
            let Some(target) = target else {
                return Err(CronHandoffError::Unreachable);
            };
            fabric
                .ask(
                    Dest::Node(target),
                    KIND_TASK_CRON_SEEN_HANDOFF,
                    payload,
                    deadline,
                )
                .await
                .map_err(|_: AskError| CronHandoffError::Unreachable)
        })
    }

    /// schedule 模板扇出：与 probe 同一条有界并发扇出，原样回传每个成员的应答。
    /// 送不到的成员靠 owner 的周期性重宣告收敛。
    fn announce_schedule(&self, payload: Bytes, deadline: Duration) -> CronAnnounceFuture {
        let round = self.round(KIND_TASK_CRON_ADMIT, payload, deadline);
        Box::pin(async move { round.await.replies })
    }

    /// 定向重宣告：本机持有 record 但归属是 Foreign 时，只把模板投给当前 owner。
    /// 与 `ownership` 用同一次 HRW 判定，剔除本机后选 winner，避免把 ask 发给自己；
    /// 单目标而不是全量扇出，周期性重宣告才不会退回 O(N^2) 广播。
    fn announce_schedule_to_owner(
        &self,
        schedule: &[u8; 16],
        payload: Bytes,
        deadline: Duration,
    ) -> CronAnnounceFuture {
        let digest = placement::key_digest("kxed.cron", &hex(schedule));
        let local = self.fabric.local_id();
        let target = self.fabric.with_placement_schedulers(|nodes, verdict| {
            let successors = nodes
                .iter()
                .copied()
                .filter(|node| *node != local)
                .collect::<Vec<_>>();
            placement::hrw_winner(digest, &successors).filter(|_| verdict.holds())
        });
        let fabric = self.fabric.clone();
        Box::pin(async move {
            let Some(target) = target else {
                return Vec::new();
            };
            fabric
                .ask(Dest::Node(target), KIND_TASK_CRON_ADMIT, payload, deadline)
                .await
                .ok()
                .into_iter()
                .collect()
        })
    }

    fn cancel_schedule(&self, payload: Bytes, deadline: Duration) -> CronRoundFuture {
        self.round(KIND_TASK_CRON_CANCEL, payload, deadline)
    }

    fn probe_schedule(&self, payload: Bytes, deadline: Duration) -> CronRoundFuture {
        self.round(KIND_TASK_CRON_ADMIT, payload, deadline)
    }
}

/// `key_digest` 只接受 `&str`，cron schedule id 是内容派生的原始字节，
/// 这里做一次无歧义的定长十六进制编码。
fn hex(bytes: &[u8; 16]) -> String {
    const_hex::encode(bytes)
}

#[cfg(test)]
mod tests;
