use super::deadline::{deadline_after, HasDeadline};
use super::quota::PeerQuota;
use super::shards::{self, ShardedSlots};
use super::Settle;
use crate::fabric::budget::LeasePermit;
use crate::fabric::metrics::Metrics;
use crate::fabric::types::{AckError, NodeId, ACK_SLOTS, PEER_ACK_SLOTS};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

struct AckSlot {
    tx: oneshot::Sender<Result<(), AckError>>,
    deadline: Instant,
    /// 登记这条 ack 的 session route token：同 peer 的另一条 session 关闭或在另一条 session 上回来的 AckBatch 都不得结算它。
    route: u64,
    _quota: LeasePermit,
}

impl HasDeadline for AckSlot {
    fn deadline(&self) -> Instant {
        self.deadline
    }
}

/// 调用方 future 被取消时立即归还槽位。对端不回 AckBatch 时若等到 deadline 才释放，累积的槽位会让全进程的 tell_acked 都 Overloaded。
pub struct PendingAck {
    table: Arc<AckTable>,
    peer: NodeId,
    route: u64,
    id: u128,
    receiver: oneshot::Receiver<Result<(), AckError>>,
    resolved: bool,
}

impl Future for PendingAck {
    type Output = Result<(), AckError>;

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let output = std::task::ready!(Pin::new(&mut self.receiver).poll(context));
        self.resolved = true;
        Poll::Ready(output.unwrap_or(Err(AckError::Closed)))
    }
}

impl Drop for PendingAck {
    fn drop(&mut self) {
        if !self.resolved {
            self.table.cancel(self.peer, self.route, self.id);
        }
    }
}

/// 与 [`super::AskTable`] 同样分片，同一 fan-out id 发往不同 peer 时按 peer 落到不同分片。
pub struct AckTable {
    slots: ShardedSlots<(NodeId, u128), AckSlot>,
    metrics: Arc<Metrics>,
    quota: PeerQuota,
}

fn spread(peer: NodeId, id: u128) -> u128 {
    peer.0 ^ id
}

impl AckTable {
    pub fn new(metrics: Arc<Metrics>) -> Self {
        Self {
            slots: ShardedSlots::new(ACK_SLOTS),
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
    ) -> Result<oneshot::Receiver<Result<(), AckError>>, AckError> {
        if !self.slots.try_reserve(&self.metrics.ack_in_flight) {
            self.metrics.ack_table_full.fetch_add(1, Ordering::Relaxed);
            return Err(AckError::Overloaded);
        }
        let Some(quota) = self.quota.try_acquire(peer) else {
            self.release(1);
            self.metrics
                .ack_peer_quota_full
                .fetch_add(1, Ordering::Relaxed);
            return Err(AckError::Overloaded);
        };
        let (tx, rx) = oneshot::channel();
        let slot = AckSlot {
            tx,
            deadline: deadline_after(deadline),
            route,
            _quota: quota,
        };
        let replaced = self.slots.shard(spread(peer, id)).insert((peer, id), slot);
        self.release(usize::from(replaced.is_some()));
        Ok(rx)
    }

    fn release(&self, count: usize) {
        shards::release(&self.metrics.ack_in_flight, count);
    }

    fn take_all(&self, slots: Vec<AckSlot>) -> Vec<AckSlot> {
        self.release(slots.len());
        slots
    }

    pub fn register(
        self: &Arc<Self>,
        peer: NodeId,
        route: u64,
        id: u128,
        deadline: Duration,
    ) -> Result<PendingAck, AckError> {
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
        let mut shard = self.slots.shard(spread(peer, id));
        if shard
            .get(&(peer, id))
            .is_some_and(|slot| slot.route == route)
        {
            let removed = shard.remove(&(peer, id));
            drop(shard);
            self.release(usize::from(removed.is_some()));
        }
    }

    /// 返回登记在别的 session 上、因而没有结算的 id 个数。一批 id 散在多个分片，逐个取锁移出。
    pub fn complete_batch(
        &self,
        peer: NodeId,
        route: u64,
        ids: impl IntoIterator<Item = u128>,
    ) -> usize {
        let mut slots: [Option<AckSlot>; crate::fabric::types::ACK_BATCH_IDS] =
            std::array::from_fn(|_| None);
        let (mut count, mut foreign) = (0, 0);
        for id in ids {
            match self.take_from(peer, route, id) {
                (Settle::Completed, Some(slot)) => {
                    slots[count] = Some(slot);
                    count += 1;
                }
                (Settle::Foreign, _) => foreign += 1,
                _ => {}
            }
        }
        self.release(count);
        for slot in slots.into_iter().take(count).flatten() {
            let _ = slot.tx.send(Ok(()));
        }
        foreign
    }

    fn take_from(&self, peer: NodeId, route: u64, id: u128) -> (Settle, Option<AckSlot>) {
        let mut shard = self.slots.shard(spread(peer, id));
        match shard.get(&(peer, id)) {
            None => (Settle::Unknown, None),
            Some(slot) if slot.route != route => (Settle::Foreign, None),
            Some(_) => (Settle::Completed, shard.remove(&(peer, id))),
        }
    }

    /// 由发起方自己结算（入队失败、同批其他目标失败），不校验来源。
    pub fn remove(&self, peer: NodeId, id: u128, result: AckError) {
        let slot = self.slots.shard(spread(peer, id)).remove(&(peer, id));
        if let Some(slot) = slot {
            self.release(1);
            let _ = slot.tx.send(Err(result));
        }
    }

    /// 由入站 Reject frame 结算：只有登记该 ack 的那条 session 才能结算它。
    pub fn remove_from(&self, peer: NodeId, route: u64, id: u128, result: AckError) -> Settle {
        let (outcome, slot) = self.take_from(peer, route, id);
        if let Some(slot) = slot {
            self.release(1);
            let _ = slot.tx.send(Err(result));
        }
        outcome
    }

    pub fn fail_session(&self, peer: NodeId, route: u64, err: AckError) {
        let failed = self.take_all(
            self.slots
                .extract_if(|(slot_peer, _), slot| *slot_peer == peer && slot.route == route),
        );
        for slot in failed {
            let _ = slot.tx.send(Err(err.clone()));
        }
    }

    /// 在途计数在登记前预占、移出后归还，读到 0 时表里没有可过期的项；
    /// 与并发插入的竞争至多把新项的超时推迟一个清扫周期。
    pub fn sweep(&self) {
        if self.metrics.ack_in_flight.load(Ordering::Acquire) == 0 {
            return;
        }
        for slot in self.take_all(self.slots.expired(Instant::now())) {
            let _ = slot.tx.send(Err(AckError::Timeout));
        }
    }

    pub fn fail_all(&self, err: AckError) {
        let failed = self.take_all(self.slots.drain());
        for slot in failed {
            let _ = slot.tx.send(Err(err.clone()));
        }
    }
}
