use bytes::Bytes;
use kxed_fabric::{placement, AskErr, Dest, FabricHandle, KIND_TASK_CRON_SEEN_HANDOFF};
use kxed_task::{CronHandoffError, CronHandoffFuture, CronOwnership, CronPlacement};
use std::fmt::Write as _;
use std::time::Duration;

/// facade 私有归属判定：把 cron schedule id 喂给 Fabric 的 HRW，`kxed-task`
/// 全程只看到 [`CronOwnership`]，不认识 `NodeId`。
pub(crate) struct FabricCronPlacement {
    fabric: FabricHandle,
}

impl FabricCronPlacement {
    pub(crate) fn new(fabric: FabricHandle) -> Self {
        Self { fabric }
    }
}

impl CronPlacement for FabricCronPlacement {
    fn ownership(&self, schedule: &[u8; 16]) -> CronOwnership {
        let digest = placement::key_digest("kxed.cron", &hex(schedule));
        self.fabric.with_eligible_task_schedulers(|nodes| {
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
            .with_eligible_task_schedulers(|nodes| placement::hrw_winner(digest, nodes))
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
                .map_err(|_: AskErr| CronHandoffError::Unreachable)
        })
    }
}

/// `key_digest` 只接受 `&str`，cron schedule id 是内容派生的原始字节，
/// 这里做一次无歧义的定长十六进制编码。
fn hex(bytes: &[u8; 16]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}
