use super::deadline::{deadline_after, DeadlineMap, HasDeadline};
use super::quota::{PeerQuota, QuotaLease};
use super::Settle;
use crate::metrics::Metrics;
use crate::types::{AckErr, NodeId, ACK_SLOTS, PEER_ACK_SLOTS};
use parking_lot::Mutex;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

struct AckSlot {
    tx: oneshot::Sender<Result<(), AckErr>>,
    deadline: Instant,
    /// 登记这条 ack 的 session route token：同 peer 的另一条 session 关闭或
    /// 在另一条 session 上回来的 AckBatch 都不得结算它。
    route: u64,
    _quota: QuotaLease,
}

impl HasDeadline for AckSlot {
    fn deadline(&self) -> Instant {
        self.deadline
    }
}

/// 调用方 future 被取消时立即归还槽位。对端不回 AckBatch 时若等到 deadline 才释放，
/// 累积的槽位会让全进程的 tell_acked 都 Overloaded。
pub struct PendingAck {
    table: Arc<AckTable>,
    peer: NodeId,
    route: u64,
    id: u128,
    receiver: oneshot::Receiver<Result<(), AckErr>>,
    resolved: bool,
}

impl Future for PendingAck {
    type Output = Result<(), AckErr>;

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let output = std::task::ready!(Pin::new(&mut self.receiver).poll(context));
        self.resolved = true;
        Poll::Ready(output.unwrap_or(Err(AckErr::Closed)))
    }
}

impl Drop for PendingAck {
    fn drop(&mut self) {
        if !self.resolved {
            self.table.cancel(self.peer, self.route, self.id);
        }
    }
}

pub struct AckTable {
    inner: Mutex<DeadlineMap<(NodeId, u128), AckSlot>>,
    metrics: Arc<Metrics>,
    quota: PeerQuota,
}

impl AckTable {
    pub fn new(metrics: Arc<Metrics>) -> Self {
        Self {
            inner: Mutex::new(DeadlineMap::new(ACK_SLOTS)),
            metrics,
            quota: PeerQuota::new(PEER_ACK_SLOTS),
        }
    }

    pub fn insert(
        &self,
        peer: NodeId,
        route: u64,
        id: u128,
        deadline: Duration,
    ) -> Result<oneshot::Receiver<Result<(), AckErr>>, AckErr> {
        let mut g = self.inner.lock();
        if g.len() >= ACK_SLOTS {
            self.metrics.ack_table_full.fetch_add(1, Ordering::Relaxed);
            return Err(AckErr::Overloaded);
        }
        let Some(quota) = self.quota.try_acquire(peer) else {
            self.metrics
                .ack_peer_quota_full
                .fetch_add(1, Ordering::Relaxed);
            return Err(AckErr::Overloaded);
        };
        let (tx, rx) = oneshot::channel();
        g.insert(
            (peer, id),
            AckSlot {
                tx,
                deadline: deadline_after(deadline),
                route,
                _quota: quota,
            },
        );
        self.metrics.set_ack_inflight(g.len());
        Ok(rx)
    }

    pub fn register(
        self: &Arc<Self>,
        peer: NodeId,
        route: u64,
        id: u128,
        deadline: Duration,
    ) -> Result<PendingAck, AckErr> {
        let receiver = self.insert(peer, route, id, deadline)?;
        Ok(PendingAck {
            table: self.clone(),
            peer,
            route,
            id,
            receiver,
            resolved: false,
        })
    }

    #[cfg(test)]
    pub(crate) fn peer_quota_used(&self, peer: NodeId) -> usize {
        self.quota.used(peer)
    }

    fn cancel(&self, peer: NodeId, route: u64, id: u128) {
        let mut g = self.inner.lock();
        if g.get(&(peer, id)).is_some_and(|slot| slot.route == route) {
            g.remove(&(peer, id));
        }
        self.metrics.set_ack_inflight(g.len());
    }

    /// 返回登记在别的 session 上、因而没有结算的 id 个数。
    pub fn complete_batch(
        &self,
        peer: NodeId,
        route: u64,
        ids: impl IntoIterator<Item = u128>,
    ) -> usize {
        let (slots, count, foreign) = {
            let mut g = self.inner.lock();
            let mut slots: [Option<AckSlot>; crate::types::ACK_BATCH_IDS] =
                std::array::from_fn(|_| None);
            let (mut count, mut foreign) = (0, 0);
            for id in ids {
                match g.get(&(peer, id)) {
                    None => continue,
                    Some(slot) if slot.route != route => {
                        foreign += 1;
                        continue;
                    }
                    Some(_) => {}
                }
                if let Some(slot) = g.remove(&(peer, id)) {
                    slots[count] = Some(slot);
                    count += 1;
                }
            }
            self.metrics.set_ack_inflight(g.len());
            (slots, count, foreign)
        };
        for slot in slots.into_iter().take(count).flatten() {
            let _ = slot.tx.send(Ok(()));
        }
        foreign
    }

    /// 由发起方自己结算（入队失败、同批其他目标失败），不校验来源。
    pub fn remove(&self, peer: NodeId, id: u128, result: AckErr) {
        let slot = {
            let mut g = self.inner.lock();
            let slot = g.remove(&(peer, id));
            self.metrics.set_ack_inflight(g.len());
            slot
        };
        if let Some(slot) = slot {
            let _ = slot.tx.send(Err(result));
        }
    }

    /// 由入站 Reject frame 结算：只有登记该 ack 的那条 session 才能结算它。
    pub fn remove_from(&self, peer: NodeId, route: u64, id: u128, result: AckErr) -> Settle {
        let (slot, outcome) = {
            let mut g = self.inner.lock();
            let outcome = match g.get(&(peer, id)) {
                None => Settle::Unknown,
                Some(slot) if slot.route == route => Settle::Completed,
                Some(_) => Settle::Foreign,
            };
            let slot = (outcome == Settle::Completed)
                .then(|| g.remove(&(peer, id)))
                .flatten();
            self.metrics.set_ack_inflight(g.len());
            (slot, outcome)
        };
        if let Some(slot) = slot {
            let _ = slot.tx.send(Err(result));
        }
        outcome
    }

    pub fn fail_session(&self, peer: NodeId, route: u64, err: AckErr) {
        let failed = {
            let mut g = self.inner.lock();
            let slots =
                g.extract_if(|(slot_peer, _), slot| *slot_peer == peer && slot.route == route);
            self.metrics.set_ack_inflight(g.len());
            slots
        };
        for slot in failed {
            let _ = slot.tx.send(Err(err.clone()));
        }
    }

    /// 在途数 gauge 在每次增删的锁内写入，读到 0 时表里没有可过期的项；
    /// 与并发插入的竞争至多把新项的超时推迟一个清扫周期。
    pub fn sweep(&self) {
        if self.metrics.ack_inflight.load(Ordering::Relaxed) == 0 {
            return;
        }
        let now = Instant::now();
        let expired = {
            let mut g = self.inner.lock();
            let slots = g.expired(now);
            self.metrics.set_ack_inflight(g.len());
            slots
        };
        for slot in expired {
            let _ = slot.tx.send(Err(AckErr::Timeout));
        }
    }

    pub fn fail_all(&self, err: AckErr) {
        let failed: Vec<_> = {
            let mut g = self.inner.lock();
            let slots = g.drain();
            self.metrics.set_ack_inflight(0);
            slots
        };
        for slot in failed {
            let _ = slot.tx.send(Err(err.clone()));
        }
    }
}
