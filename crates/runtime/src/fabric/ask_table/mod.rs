mod ack;
mod deadline;
mod quota;
mod shards;

use crate::fabric::budget::LeasePermit;
use crate::fabric::metrics::Metrics;
use crate::fabric::types::{AskError, NodeId, ReplyParts, ASK_SLOTS, PEER_ASK_SLOTS};
use deadline::{deadline_after, HasDeadline};
use quota::PeerQuota;
use shards::ShardedSlots;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

pub use ack::AckTable;

/// 在途 ask 的归属键。corr 是进程内可预测的小整数，只按 corr 查表会让任意一条已建立 session 的对端结算掉发往第三节点或本机的请求，所以远端 ask 绑定到具体 session（NodeId + route token）而不是 NodeId。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskOwner {
    Local,
    Session { peer: NodeId, route: u64 },
}

impl AskOwner {
    fn belongs_to_session(&self, peer: NodeId, route: u64) -> bool {
        matches!(self, Self::Session { peer: p, route: r } if *p == peer && *r == route)
    }
}

/// 带来源校验的结算结果。`Foreign` 表示 corr 存在但属于别的 session，是协议违规而不是竞态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settle {
    Completed,
    Unknown,
    Foreign,
}

struct Slot {
    tx: oneshot::Sender<Result<ReplyParts, AskError>>,
    deadline: Instant,
    owner: AskOwner,
    /// 本机 handler 开始执行时才创建；调用方超时或放弃时取消它，与远端 CancelAsk 对称。
    local_handler: Option<CancellationToken>,
    _quota: Option<LeasePermit>,
}

impl Slot {
    fn abandon(&self) {
        if let Some(token) = &self.local_handler {
            token.cancel();
        }
    }
}

impl HasDeadline for Slot {
    fn deadline(&self) -> Instant {
        self.deadline
    }
}

/// 按 corr 分片，每次结算只锁一个分片；全表上限与在途 gauge 由 `ask_in_flight` 原子计数统一记账。
pub struct AskTable {
    slots: ShardedSlots<u128, Slot>,
    metrics: Arc<Metrics>,
    quota: PeerQuota,
}

impl AskTable {
    pub fn new(metrics: Arc<Metrics>) -> Self {
        Self::with_limits(metrics, ASK_SLOTS, PEER_ASK_SLOTS)
    }

    /// loom 模型跑不到默认上限，按同一套判定用较小容量构造。
    fn with_limits(metrics: Arc<Metrics>, slots: usize, peer_slots: usize) -> Self {
        Self {
            slots: ShardedSlots::new(slots),
            metrics,
            quota: PeerQuota::new(peer_slots),
        }
    }

    pub fn insert(
        &self,
        corr: u128,
        owner: AskOwner,
        deadline: Duration,
    ) -> Result<oneshot::Receiver<Result<ReplyParts, AskError>>, AskError> {
        if !self.slots.try_reserve(&self.metrics.ask_in_flight) {
            self.metrics.ask_table_full.fetch_add(1, Ordering::Relaxed);
            return Err(AskError::Overloaded);
        }
        let quota = match owner {
            AskOwner::Local => None,
            AskOwner::Session { peer, .. } => {
                let Some(lease) = self.quota.try_acquire(peer) else {
                    self.release(1);
                    self.metrics
                        .ask_peer_quota_full
                        .fetch_add(1, Ordering::Relaxed);
                    return Err(AskError::Overloaded);
                };
                Some(lease)
            }
        };
        let (tx, rx) = oneshot::channel();
        let slot = Slot {
            tx,
            deadline: deadline_after(deadline),
            owner,
            local_handler: None,
            _quota: quota,
        };
        let replaced = self.slots.shard(corr).insert(corr, slot);
        self.release(usize::from(replaced.is_some()));
        Ok(rx)
    }

    fn release(&self, count: usize) {
        shards::release(&self.metrics.ask_in_flight, count);
    }

    fn take(&self, corr: u128) -> Option<Slot> {
        let slot = self.slots.shard(corr).remove(&corr);
        self.release(usize::from(slot.is_some()));
        slot
    }

    fn take_all(&self, slots: Vec<Slot>) -> Vec<Slot> {
        self.release(slots.len());
        slots
    }

    /// 返回 `None` 表示调用方已经超时或放弃，本机 handler 不必再执行。
    pub(crate) fn local_handler_cancellation(&self, corr: u128) -> Option<CancellationToken> {
        let mut guard = self.slots.shard(corr);
        let slot = guard
            .get_mut(&corr)
            .filter(|slot| slot.owner == AskOwner::Local)?;
        Some(
            slot.local_handler
                .get_or_insert_with(CancellationToken::new)
                .clone(),
        )
    }

    /// 由发起方自己结算（入队失败、本机 handler 完成、shutdown），不校验来源。
    pub fn complete(&self, corr: u128, result: Result<ReplyParts, AskError>) {
        let slot = self.take(corr);
        self.settle(slot, result);
    }

    /// 由入站 frame 结算：只有登记该 corr 的那条 session 才能结算它。
    pub fn complete_from(
        &self,
        peer: NodeId,
        route: u64,
        corr: u128,
        result: Result<ReplyParts, AskError>,
    ) -> Settle {
        let (slot, outcome) = {
            let mut guard = self.slots.shard(corr);
            let outcome = match guard.get(&corr) {
                None => Settle::Unknown,
                Some(slot) if slot.owner.belongs_to_session(peer, route) => Settle::Completed,
                Some(_) => Settle::Foreign,
            };
            let slot = (outcome == Settle::Completed)
                .then(|| guard.remove(&corr))
                .flatten();
            (slot, outcome)
        };
        self.release(usize::from(slot.is_some()));
        self.settle(slot, result);
        outcome
    }

    fn settle(&self, slot: Option<Slot>, result: Result<ReplyParts, AskError>) {
        if let Some(slot) = slot {
            if result.is_ok() {
                self.metrics.ask_ok.fetch_add(1, Ordering::Relaxed);
            }
            let _ = slot.tx.send(result);
        }
    }

    pub fn cancel(&self, corr: u128) {
        if let Some(slot) = self.take(corr) {
            slot.abandon();
        }
    }

    /// 空闲时不取锁：在途计数在登记前预占、移出后归还，读到 0 时表里没有可过期的项；
    /// 与并发插入的竞争至多把新项的超时推迟一个清扫周期。
    pub fn sweep(&self) {
        if self.metrics.ask_in_flight.load(Ordering::Acquire) == 0 {
            return;
        }
        let expired = self.take_all(self.slots.expired(Instant::now()));
        for slot in expired {
            self.metrics.ask_timeout.fetch_add(1, Ordering::Relaxed);
            slot.abandon();
            let _ = slot.tx.send(Err(AskError::Timeout));
        }
    }

    /// 只结算该 session 自己登记的请求：同 peer 的另一条 session 被拒绝或退休时，健康 session 上的在途 ask 不受影响。
    pub fn fail_session(&self, peer: NodeId, route: u64, err: AskError) {
        let failed = self.take_all(
            self.slots
                .extract_if(|_, slot| slot.owner.belongs_to_session(peer, route)),
        );
        for slot in failed {
            let _ = slot.tx.send(Err(err.clone()));
        }
    }

    /// 结算还没开始执行的本机 ask：handler 从未运行，调用方可以按 never-delivered 处理。
    pub fn fail_unstarted_local(&self, err: AskError) {
        let failed =
            self.take_all(self.slots.extract_if(|_, slot| {
                slot.owner == AskOwner::Local && slot.local_handler.is_none()
            }));
        for slot in failed {
            let _ = slot.tx.send(Err(err.clone()));
        }
    }

    pub fn fail_all(&self, err: AskError) {
        let failed = self.take_all(self.slots.drain());
        for slot in failed {
            let _ = slot.tx.send(Err(err.clone()));
        }
    }
    #[cfg(all(test, kxed_loom))]
    fn in_flight(&self) -> u64 {
        self.metrics.ask_in_flight.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests;

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::{AskOwner, AskTable};
    use crate::fabric::metrics::Metrics;
    use crate::fabric::types::NodeId;
    use loom::sync::Arc;
    use loom::thread;
    use std::sync::Arc as StdArc;
    use std::time::Duration;

    /// 容量 3、单 peer 份额 2，两个线程各登记两条：恰好 3 条在途，多出的那条被拒，peer 份额不被越过。
    #[test]
    fn concurrent_inserts_stop_exactly_at_the_table_limit() {
        loom::model(|| {
            let table = Arc::new(AskTable::with_limits(StdArc::new(Metrics::default()), 3, 2));
            let workers = (0..2u128).map(|worker| {
                let table = Arc::clone(&table);
                thread::spawn(move || {
                    (0..2u128)
                        .map(|corr| {
                            let owner = AskOwner::Session {
                                peer: NodeId(1 + worker),
                                route: 1,
                            };
                            let inserted = table
                                .insert(worker * 2 + corr, owner, Duration::from_secs(60))
                                .is_ok();
                            assert!(table.in_flight() <= 3);
                            assert!(table.quota.used(NodeId(1 + worker)) <= 2);
                            inserted
                        })
                        .collect::<Vec<bool>>()
                })
            });
            let granted: usize = workers
                .map(|worker| {
                    worker
                        .join()
                        .unwrap()
                        .into_iter()
                        .filter(|inserted| *inserted)
                        .count()
                })
                .sum();
            assert_eq!(granted, 3);
            assert_eq!(table.in_flight(), 3);
        });
    }
}
