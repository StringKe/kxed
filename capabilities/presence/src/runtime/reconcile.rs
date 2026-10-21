use super::sync_backoff::SyncBackoff;
use super::PresenceRuntime;
use crate::types::{SyncedPeer, FULL_SYNC_INTERVAL, OWNER_SWEEP_BATCH, RECONCILE_INTERVAL};
use kxed_fabric::{NodeId, Uid};
use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};
use std::time::Instant;
use tokio::sync::Notify;
use tokio::time::Instant as TokioInstant;

impl PresenceRuntime {
    fn snapshot(&self) -> (u64, Vec<(Uid, u64)>) {
        let revision = {
            let _mutation = self.mutation.lock();
            self.next_sequence()
        };
        let entries = self.fabric.presence().owner_entries(self.fabric.local_id());
        (revision, entries)
    }

    fn prune_remote_state(&self, live: &HashMap<NodeId, u64>) {
        let local = self.fabric.local_id();
        let mut departed = Vec::new();
        let stale = |node: &NodeId, generation: u64| {
            *node != local && !live.get(node).is_some_and(|current| *current == generation)
        };
        self.owner_versions.lock().retain(|node, version| {
            if stale(node, version.generation) {
                departed.push((*node, version.generation));
            }
            live.get(node)
                .is_some_and(|generation| *generation == version.generation)
        });
        self.pending_syncs.lock().retain(|node, pending| {
            if stale(node, pending.generation) {
                departed.push((*node, pending.generation));
            }
            live.get(node)
                .is_some_and(|generation| *generation == pending.generation)
        });
        departed.sort_unstable();
        departed.dedup();
        // Entry 守卫与节点判死之间有一个 mailbox 排队窗口，窗口内按该代重建的路由在这里兜底清掉；
        // 只清该代，同一 NodeId 新一代已写入的路由不受影响。
        for (node, generation) in departed {
            self.fabric.presence().evict_generation(node, generation);
        }
        self.sync_health.retain_live(live);
    }

    /// snapshot 收尾的 stale route 清扫在这里分批执行，因此不占用 Fabric session reader。
    pub(crate) async fn sweep_owner_routes(&self) {
        while self.fabric.presence().sweep_owner_sync(OWNER_SWEEP_BATCH) {
            if self.closed.load(Ordering::Acquire) {
                return;
            }
            tokio::task::yield_now().await;
        }
    }

    async fn maintain(&self) -> HashMap<NodeId, u64> {
        self.sweep_owner_routes().await;
        let live: HashMap<_, _> = self.fabric.live_node_generations().into_iter().collect();
        self.prune_remote_state(&live);
        self.prune_tracking(&live);
        self.reclaim_orphaned_routes();
        live
    }

    /// 慢而未死的对端能把一轮快照拖到分钟级；清扫、死节点清理和孤儿 route 重发
    /// 不能跟着等整轮，发送期间按 tick 穿插执行。
    async fn while_maintaining<T>(&self, work: impl Future<Output = T>) -> T {
        let mut work = std::pin::pin!(work);
        let first = TokioInstant::now() + RECONCILE_INTERVAL;
        let mut ticker = tokio::time::interval_at(first, RECONCILE_INTERVAL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                output = &mut work => return output,
                _ = ticker.tick() => {
                    self.maintain().await;
                }
            }
        }
    }

    async fn reconcile_once(
        &self,
        synced: &mut HashMap<NodeId, SyncedPeer>,
        backoff: &mut SyncBackoff,
    ) {
        let _lifecycle = self.lifecycle.lock().await;
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        // 对端拒收的原因已消除，退避不能再把恢复推迟到全量周期。
        if self.rebase_runaway_clock() {
            *backoff = SyncBackoff::default();
        }
        let live = self.maintain().await;
        self.sync_tracking(&live).await;
        synced.retain(|node, state| {
            live.get(node)
                .is_some_and(|generation| *generation == state.generation)
        });
        backoff.retain_live(&live);
        for peer in std::mem::take(&mut *self.recovery_peers.lock()) {
            synced.remove(&peer);
        }

        let recovery_revision = self.recovery_revision.load(Ordering::Acquire);
        let now = Instant::now();
        let due: Vec<_> = live
            .iter()
            .filter(|(node, _)| **node != self.fabric.local_id())
            .filter(|(node, generation)| !backoff.waiting(**node, **generation, now))
            .filter(|(node, generation)| {
                synced.get(node).is_none_or(|state| {
                    state.generation != **generation
                        || state.recovery_revision != recovery_revision
                        || state.completed_at.elapsed() >= FULL_SYNC_INTERVAL
                })
            })
            .map(|(node, generation)| (*node, *generation))
            .collect();
        if due.is_empty() {
            return;
        }

        let (revision, entries) = self.snapshot();
        let completed = self
            .while_maintaining(self.send_snapshot(&due, revision, entries.as_slice()))
            .await;
        // 并发的成功 mutation 由增量帧送达，接收端不会因此作废快照；漏投的对端才需要再发一轮。
        let authoritative = self.recovery_revision.load(Ordering::Acquire) == recovery_revision;
        let recovering = self.recovery_peers.lock().clone();
        if !self.closed.load(Ordering::Acquire) {
            let now = Instant::now();
            for (peer, generation) in &due {
                if !completed.iter().any(|(done, _)| done == peer) {
                    backoff.failed(*peer, *generation, now);
                }
            }
        }
        for (peer, generation) in completed {
            backoff.succeeded(peer);
            self.sync_health.record_complete(peer);
            if authoritative && !recovering.contains(&peer) {
                synced.insert(
                    peer,
                    SyncedPeer {
                        generation,
                        recovery_revision,
                        completed_at: Instant::now(),
                    },
                );
            } else {
                synced.remove(&peer);
            }
        }
    }
}

pub(super) async fn reconcile_loop(runtime: Weak<PresenceRuntime>, close_notify: Arc<Notify>) {
    let mut ticker = tokio::time::interval(RECONCILE_INTERVAL);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut synced = HashMap::new();
    let mut backoff = SyncBackoff::default();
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
            _ = ticker.tick() => {}
        }
        let Some(runtime) = runtime.upgrade() else {
            return;
        };
        if runtime.closed.load(Ordering::Acquire) {
            return;
        }
        runtime.reconcile_once(&mut synced, &mut backoff).await;
    }
}
