use super::cancel::retry_pending_cancels;
use super::fence::revalidate_suspects;
use crate::runtime::{announce_owned_templates, RuntimeShared};
use crate::TaskFuture;
use futures_util::stream::FuturesUnordered;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

type Rounds = FuturesUnordered<TaskFuture<'static, ()>>;

/// cron 的三条周期性旁路：停摆确认、模板重宣告与取消重试。每条各占一个槽位，
/// 上一轮没跑完就跳过这一拍。没有槽位约束时，一轮里 32 条全部超时就要 32 秒，
/// 超过 30 秒的周期，重复轮次会在周期边界上无限堆积。
pub(in crate::runtime) struct CronBackground {
    fence: Arc<AtomicBool>,
    announce: Arc<AtomicBool>,
    retry: Arc<AtomicBool>,
}

impl CronBackground {
    pub fn new() -> Self {
        Self {
            fence: Arc::new(AtomicBool::new(false)),
            announce: Arc::new(AtomicBool::new(false)),
            retry: Arc::new(AtomicBool::new(false)),
        }
    }

    /// 每一拍心跳都尝试推进一批 suspect。一批只处理 `cron_transfer_limit` 条，
    /// 而 `cron_schedules` 可以是它的几十倍：只在检测到停摆的那一拍推一次的话，
    /// 超出首批的 record 会永久停在 suspect，再也不触发也不落地结论。
    pub fn on_heartbeat(&self, stalled: bool, shared: &Arc<RuntimeShared>, out: &mut Rounds) {
        if stalled {
            shared.cron.mark_all_suspect();
        }
        if shared.cron.has_suspects() {
            self.spawn(&self.fence, revalidate_suspects(shared.clone()), out);
        }
    }

    pub fn on_announce(&self, shared: &Arc<RuntimeShared>, out: &mut Rounds) {
        self.spawn(
            &self.announce,
            announce_owned_templates(shared.clone()),
            out,
        );
        self.spawn(&self.retry, retry_pending_cancels(shared.clone()), out);
    }

    fn spawn(&self, slot: &Arc<AtomicBool>, round: TaskFuture<'static, ()>, out: &mut Rounds) {
        if slot.swap(true, Ordering::AcqRel) {
            return;
        }
        let slot = slot.clone();
        out.push(Box::pin(async move {
            round.await;
            slot.store(false, Ordering::Release);
        }));
    }
}
