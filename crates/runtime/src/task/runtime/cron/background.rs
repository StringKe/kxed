use super::cancel::retry_pending_cancels;
use super::fence::revalidate_suspects;
use crate::task::runtime::{announce_owned_templates, RuntimeShared};
use crate::task::sync::atomic::{AtomicBool, Ordering};
use crate::task::sync::Arc as SyncArc;
use crate::task::TaskFuture;
use futures_util::stream::FuturesUnordered;
use std::sync::Arc;

type Rounds = FuturesUnordered<TaskFuture<'static, ()>>;

/// 周期旁路的一拍槽位：上一轮没跑完就跳过这一拍，轮末由 guard 释放。
pub(in crate::task::runtime) struct CronSlot {
    held: AtomicBool,
}

impl CronSlot {
    pub fn new() -> SyncArc<Self> {
        SyncArc::new(Self {
            held: AtomicBool::new(false),
        })
    }

    pub fn begin_round(&self) -> bool {
        !self.held.swap(true, Ordering::AcqRel)
    }

    pub fn release(&self) {
        self.held.store(false, Ordering::Release);
    }
}

pub(in crate::task::runtime) struct CronSlotGuard(SyncArc<CronSlot>);

impl Drop for CronSlotGuard {
    fn drop(&mut self) {
        self.0.release();
    }
}

/// cron 周期性旁路（停摆确认、模板重宣告、取消重试）：各占单槽，当前轮未完成则跳过本拍以免跨周期堆积。
pub(in crate::task::runtime) struct CronBackground {
    fence: SyncArc<CronSlot>,
    announce: SyncArc<CronSlot>,
    retry: SyncArc<CronSlot>,
}

impl CronBackground {
    pub fn new() -> Self {
        Self {
            fence: CronSlot::new(),
            announce: CronSlot::new(),
            retry: CronSlot::new(),
        }
    }

    /// 每拍心跳推进一批（至多 `cron_transfer_limit` 条）suspect，确保超出单批上限的记录持续得到处理。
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

    fn spawn(&self, slot: &SyncArc<CronSlot>, round: TaskFuture<'static, ()>, out: &mut Rounds) {
        if !slot.begin_round() {
            return;
        }
        let guard = CronSlotGuard(slot.clone());
        out.push(Box::pin(async move {
            round.await;
            drop(guard);
        }));
    }
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::CronSlot;
    use loom::thread;

    /// 两个并发拍只有一个抢到槽位，跑完释放后下一拍能重新进入。
    #[test]
    fn one_round_holds_a_slot_and_the_next_beat_reclaims_it() {
        loom::model(|| {
            let slot = CronSlot::new();
            let claim = || {
                let slot = slot.clone();
                thread::spawn(move || slot.begin_round())
            };
            let first = claim();
            let second = claim();
            let first = first.join().unwrap();
            let second = second.join().unwrap();
            assert!(first ^ second);
            slot.release();
            assert!(slot.begin_round());
        });
    }
}
