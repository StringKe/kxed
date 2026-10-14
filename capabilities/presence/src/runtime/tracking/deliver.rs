//! 成员变化的投递：调用方在跟踪锁内入队并唤醒投递任务，订阅请求与对端帧接纳不替别人做扇出。
//! 积压超过上限时丢掉增量，涉及的 topic 改由宿主按当时的全量重同步。

use super::{diff, Tracking};
use crate::runtime::PresenceRuntime;
use crate::tracking::MAX_PENDING_CHANGES;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};
use tokio::sync::Notify;

impl PresenceRuntime {
    /// 在跟踪锁内调用，入队顺序就是发生顺序；没有登记宿主时不留存。
    pub(super) fn queue_changes(&self, tracking: &mut Tracking, changes: super::table::Changes) {
        if changes.is_empty() || self.presence_listener.get().is_none() {
            return;
        }
        let Tracking {
            pending, resync, ..
        } = tracking;
        pending.extend(
            changes
                .into_iter()
                .filter(|(topic, _)| !resync.contains(topic)),
        );
        if pending.len() > MAX_PENDING_CHANGES {
            resync.extend(std::mem::take(pending).into_iter().map(|(topic, _)| topic));
        }
        self.presence_wake.notify_one();
    }

    /// 只由投递任务调用，listener 因此串行、按发生顺序收到变化。重同步的 topic 先于增量交出：
    /// 它们的积压已被丢弃，之后入队的增量与宿主读到的全量重叠时按成员 id 幂等。
    /// 每次唤醒只交出一批，这一批之后入队的变化已经再次唤醒，投递任务在两批之间让出 worker。
    fn deliver_changes(&self) {
        let Some(listener) = self.presence_listener.get() else {
            return;
        };
        let (changes, resync) = {
            let mut tracking = self.tracking.lock();
            (
                std::mem::take(&mut tracking.pending),
                std::mem::take(&mut tracking.resync),
            )
        };
        for topic in &resync {
            listener.presence_resync(topic);
        }
        for diff in diff::merge(changes) {
            listener.presence_changed(&diff);
        }
    }
}

pub(in crate::runtime) async fn delivery_loop(
    runtime: Weak<PresenceRuntime>,
    wake: Arc<Notify>,
    close_notify: Arc<Notify>,
) {
    loop {
        let mut closing = std::pin::pin!(close_notify.notified());
        closing.as_mut().enable();
        if runtime
            .upgrade()
            .is_none_or(|runtime| runtime.closed.load(Ordering::Acquire))
        {
            return;
        }
        tokio::select! {
            _ = closing => return,
            _ = wake.notified() => {}
        }
        let Some(runtime) = runtime.upgrade() else {
            return;
        };
        if runtime.closed.load(Ordering::Acquire) {
            return;
        }
        runtime.deliver_changes();
    }
}
