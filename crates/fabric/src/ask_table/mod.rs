mod ack;
mod deadline;
mod quota;

use crate::metrics::Metrics;
use crate::types::{AskErr, NodeId, ReplyParts, ASK_SLOTS, PEER_ASK_SLOTS};
use deadline::{deadline_after, DeadlineMap, HasDeadline};
use parking_lot::Mutex;
use quota::{PeerQuota, QuotaLease};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

pub use ack::AckTable;

/// 在途 ask 的归属键。corr 是进程内可预测的小整数，只按 corr 查表会让任意
/// 一条已建立 session 的对端结算掉发往第三节点或本机的请求，所以远端 ask
/// 绑定到具体 session（NodeId + route token）而不是 NodeId。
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

/// 带来源校验的结算结果。`Foreign` 表示 corr 存在但属于别的 session，
/// 是协议违规而不是竞态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settle {
    Completed,
    Unknown,
    Foreign,
}

struct Slot {
    tx: oneshot::Sender<Result<ReplyParts, AskErr>>,
    deadline: Instant,
    owner: AskOwner,
    /// 本机 handler 开始执行时才创建；调用方超时或放弃时取消它，与远端 CancelAsk 对称。
    local_handler: Option<CancellationToken>,
    _quota: Option<QuotaLease>,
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

pub struct AskTable {
    inner: Mutex<DeadlineMap<u128, Slot>>,
    metrics: Arc<Metrics>,
    quota: PeerQuota,
}

impl AskTable {
    pub fn new(metrics: Arc<Metrics>) -> Self {
        Self {
            inner: Mutex::new(DeadlineMap::new(ASK_SLOTS)),
            metrics,
            quota: PeerQuota::new(PEER_ASK_SLOTS),
        }
    }

    pub fn insert(
        &self,
        corr: u128,
        owner: AskOwner,
        deadline: Duration,
    ) -> Result<oneshot::Receiver<Result<ReplyParts, AskErr>>, AskErr> {
        let mut g = self.inner.lock();
        if g.len() >= ASK_SLOTS {
            self.metrics.ask_table_full.fetch_add(1, Ordering::Relaxed);
            return Err(AskErr::Overloaded);
        }
        let quota = match owner {
            AskOwner::Local => None,
            AskOwner::Session { peer, .. } => {
                let Some(lease) = self.quota.try_acquire(peer) else {
                    self.metrics
                        .ask_peer_quota_full
                        .fetch_add(1, Ordering::Relaxed);
                    return Err(AskErr::Overloaded);
                };
                Some(lease)
            }
        };
        let (tx, rx) = oneshot::channel();
        g.insert(
            corr,
            Slot {
                tx,
                deadline: deadline_after(deadline),
                owner,
                local_handler: None,
                _quota: quota,
            },
        );
        self.metrics.set_ask_inflight(g.len());
        Ok(rx)
    }

    /// 返回 `None` 表示调用方已经超时或放弃，本机 handler 不必再执行。
    pub(crate) fn local_handler_cancellation(&self, corr: u128) -> Option<CancellationToken> {
        let mut guard = self.inner.lock();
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
    pub fn complete(&self, corr: u128, result: Result<ReplyParts, AskErr>) {
        let slot = {
            let mut guard = self.inner.lock();
            let slot = guard.remove(&corr);
            self.metrics.set_ask_inflight(guard.len());
            slot
        };
        self.settle(slot, result);
    }

    /// 由入站 frame 结算：只有登记该 corr 的那条 session 才能结算它。
    pub fn complete_from(
        &self,
        peer: NodeId,
        route: u64,
        corr: u128,
        result: Result<ReplyParts, AskErr>,
    ) -> Settle {
        let (slot, outcome) = {
            let mut guard = self.inner.lock();
            let outcome = match guard.get(&corr) {
                None => Settle::Unknown,
                Some(slot) if slot.owner.belongs_to_session(peer, route) => Settle::Completed,
                Some(_) => Settle::Foreign,
            };
            let slot = (outcome == Settle::Completed)
                .then(|| guard.remove(&corr))
                .flatten();
            self.metrics.set_ask_inflight(guard.len());
            (slot, outcome)
        };
        self.settle(slot, result);
        outcome
    }

    fn settle(&self, slot: Option<Slot>, result: Result<ReplyParts, AskErr>) {
        if let Some(slot) = slot {
            if result.is_ok() {
                self.metrics.ask_ok.fetch_add(1, Ordering::Relaxed);
            }
            let _ = slot.tx.send(result);
        }
    }

    pub fn cancel(&self, corr: u128) {
        let slot = {
            let mut guard = self.inner.lock();
            let slot = guard.remove(&corr);
            self.metrics.set_ask_inflight(guard.len());
            slot
        };
        if let Some(slot) = slot {
            slot.abandon();
        }
    }

    /// 空闲时不取锁：在途数 gauge 在每次增删的锁内写入，读到 0 时表里没有可过期的项；
    /// 与并发插入的竞争至多把新项的超时推迟一个清扫周期。
    pub fn sweep(&self) {
        if self.metrics.ask_inflight.load(Ordering::Relaxed) == 0 {
            return;
        }
        let now = Instant::now();
        let expired = {
            let mut g = self.inner.lock();
            let slots = g.expired(now);
            self.metrics.set_ask_inflight(g.len());
            slots
        };
        for slot in expired {
            self.metrics.ask_timeout.fetch_add(1, Ordering::Relaxed);
            slot.abandon();
            let _ = slot.tx.send(Err(AskErr::Timeout));
        }
    }

    /// 只结算该 session 自己登记的请求：同 peer 的另一条 session 被拒绝或退休
    /// 时，健康 session 上的在途 ask 不受影响。
    pub fn fail_session(&self, peer: NodeId, route: u64, err: AskErr) {
        let failed = {
            let mut g = self.inner.lock();
            let slots = g.extract_if(|_, slot| slot.owner.belongs_to_session(peer, route));
            self.metrics.set_ask_inflight(g.len());
            slots
        };
        for slot in failed {
            let _ = slot.tx.send(Err(err.clone()));
        }
    }

    /// 结算还没开始执行的本机 ask：handler 从未运行，调用方可以按 never-delivered 处理。
    pub fn fail_unstarted_local(&self, err: AskErr) {
        let failed = {
            let mut g = self.inner.lock();
            let slots = g.extract_if(|_, slot| {
                slot.owner == AskOwner::Local && slot.local_handler.is_none()
            });
            self.metrics.set_ask_inflight(g.len());
            slots
        };
        for slot in failed {
            let _ = slot.tx.send(Err(err.clone()));
        }
    }

    pub fn fail_all(&self, err: AskErr) {
        let failed: Vec<_> = {
            let mut g = self.inner.lock();
            let slots = g.drain();
            self.metrics.set_ask_inflight(0);
            slots
        };
        for slot in failed {
            let _ = slot.tx.send(Err(err.clone()));
        }
    }
}

#[cfg(test)]
mod tests;
