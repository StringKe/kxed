mod deadline;

use crate::metrics::Metrics;
use crate::types::{AckErr, AskErr, NodeId, ReplyParts, ACK_SLOTS, ASK_SLOTS};
use deadline::{DeadlineMap, HasDeadline};
use parking_lot::Mutex;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

struct Slot {
    tx: oneshot::Sender<Result<ReplyParts, AskErr>>,
    deadline: Instant,
    peer: Option<NodeId>,
}

impl HasDeadline for Slot {
    fn deadline(&self) -> Instant {
        self.deadline
    }
}

pub struct AskTable {
    inner: Mutex<DeadlineMap<u128, Slot>>,
    metrics: Arc<Metrics>,
}

impl AskTable {
    pub fn new(metrics: Arc<Metrics>) -> Self {
        Self {
            inner: Mutex::new(DeadlineMap::new(ASK_SLOTS)),
            metrics,
        }
    }

    pub fn insert(
        &self,
        corr: u128,
        peer: Option<NodeId>,
        deadline: Duration,
    ) -> Result<oneshot::Receiver<Result<ReplyParts, AskErr>>, AskErr> {
        let mut g = self.inner.lock();
        if g.len() >= ASK_SLOTS {
            return Err(AskErr::Overloaded);
        }
        let (tx, rx) = oneshot::channel();
        g.insert(
            corr,
            Slot {
                tx,
                deadline: Instant::now() + deadline,
                peer,
            },
        );
        self.metrics.set_ask_inflight(g.len());
        Ok(rx)
    }

    pub fn complete(&self, corr: u128, result: Result<ReplyParts, AskErr>) {
        let slot = {
            let mut guard = self.inner.lock();
            let slot = guard.remove(&corr);
            self.metrics.set_ask_inflight(guard.len());
            slot
        };
        if let Some(slot) = slot {
            if result.is_ok() {
                self.metrics.ask_ok.fetch_add(1, Ordering::Relaxed);
            }
            let _ = slot.tx.send(result);
        }
    }

    pub fn cancel(&self, corr: u128) {
        let mut guard = self.inner.lock();
        guard.remove(&corr);
        self.metrics.set_ask_inflight(guard.len());
    }

    pub fn sweep(&self) {
        let now = Instant::now();
        let expired = {
            let mut g = self.inner.lock();
            let slots = g.expired(now);
            self.metrics.set_ask_inflight(g.len());
            slots
        };
        for slot in expired {
            self.metrics.ask_timeout.fetch_add(1, Ordering::Relaxed);
            let _ = slot.tx.send(Err(AskErr::Timeout));
        }
    }

    pub fn fail_peer(&self, peer: NodeId, err: AskErr) {
        let failed = {
            let mut g = self.inner.lock();
            let slots = g.extract_if(|_, slot| slot.peer == Some(peer));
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

struct AckSlot {
    tx: oneshot::Sender<Result<(), AckErr>>,
    deadline: Instant,
}

impl HasDeadline for AckSlot {
    fn deadline(&self) -> Instant {
        self.deadline
    }
}

pub struct AckTable {
    inner: Mutex<DeadlineMap<(NodeId, u128), AckSlot>>,
    metrics: Arc<Metrics>,
}

impl AckTable {
    pub fn new(metrics: Arc<Metrics>) -> Self {
        Self {
            inner: Mutex::new(DeadlineMap::new(ACK_SLOTS)),
            metrics,
        }
    }

    pub fn insert(
        &self,
        peer: NodeId,
        id: u128,
        deadline: Duration,
    ) -> Result<oneshot::Receiver<Result<(), AckErr>>, AckErr> {
        let mut g = self.inner.lock();
        if g.len() >= ACK_SLOTS {
            return Err(AckErr::Overloaded);
        }
        let (tx, rx) = oneshot::channel();
        g.insert(
            (peer, id),
            AckSlot {
                tx,
                deadline: Instant::now() + deadline,
            },
        );
        self.metrics.set_ack_inflight(g.len());
        Ok(rx)
    }

    pub fn complete_batch(&self, peer: NodeId, ids: impl IntoIterator<Item = u128>) {
        let completed = {
            let mut g = self.inner.lock();
            let mut slots: [Option<AckSlot>; crate::types::ACK_BATCH_IDS] =
                std::array::from_fn(|_| None);
            let mut count = 0;
            for id in ids {
                if let Some(slot) = g.remove(&(peer, id)) {
                    slots[count] = Some(slot);
                    count += 1;
                }
            }
            self.metrics.set_ack_inflight(g.len());
            (slots, count)
        };
        for slot in completed.0.into_iter().take(completed.1).flatten() {
            let _ = slot.tx.send(Ok(()));
        }
    }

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

    pub fn fail_peer(&self, peer: NodeId, err: AckErr) {
        let failed = {
            let mut g = self.inner.lock();
            let slots = g.extract_if(|(slot_peer, _), _| *slot_peer == peer);
            self.metrics.set_ack_inflight(g.len());
            slots
        };
        for slot in failed {
            let _ = slot.tx.send(Err(err.clone()));
        }
    }

    pub fn sweep(&self) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn failing_one_peer_keeps_other_asks() {
        let metrics = Arc::new(Metrics::default());
        let table = AskTable::new(metrics);
        let a = table
            .insert(1, Some(NodeId(1)), Duration::from_secs(1))
            .unwrap();
        let b = table
            .insert(2, Some(NodeId(2)), Duration::from_secs(1))
            .unwrap();
        table.fail_peer(NodeId(1), AskErr::PeerDead);
        assert_eq!(a.await.unwrap(), Err(AskErr::PeerDead));
        table.complete(
            2,
            Ok(ReplyParts::plain(bytes::Bytes::from_static(b"ok")).unwrap()),
        );
        assert_eq!(
            b.await.unwrap().unwrap().payload(),
            &bytes::Bytes::from_static(b"ok")
        );
    }

    #[tokio::test]
    async fn ack_batch_only_completes_matching_peer() {
        let metrics = Arc::new(Metrics::default());
        let table = AckTable::new(metrics);
        let a = table.insert(NodeId(1), 7, Duration::from_secs(1)).unwrap();
        let b = table.insert(NodeId(2), 7, Duration::from_secs(1)).unwrap();
        table.complete_batch(NodeId(1), [7]);
        assert_eq!(a.await.unwrap(), Ok(()));
        table.fail_peer(NodeId(2), AckErr::PeerDead);
        assert_eq!(b.await.unwrap(), Err(AckErr::PeerDead));
    }

    #[tokio::test]
    async fn ack_deadline_completes_without_a_per_ack_timer() {
        let metrics = Arc::new(Metrics::default());
        let table = AckTable::new(metrics);
        let receiver = table
            .insert(NodeId(1), 9, Duration::from_millis(1))
            .unwrap();
        tokio::time::sleep(Duration::from_millis(2)).await;
        table.sweep();
        assert_eq!(receiver.await.unwrap(), Err(AckErr::Timeout));
    }

    #[test]
    fn cancelled_ask_releases_capacity_immediately() {
        let metrics = Arc::new(Metrics::default());
        let table = AskTable::new(metrics);
        let mut receivers = Vec::new();
        for corr in 0..ASK_SLOTS as u128 {
            receivers.push(table.insert(corr, None, Duration::from_secs(60)).unwrap());
        }
        assert!(matches!(
            table.insert(u128::MAX, None, Duration::from_secs(60)),
            Err(AskErr::Overloaded)
        ));
        table.cancel(0);
        table
            .insert(u128::MAX, None, Duration::from_secs(60))
            .unwrap();
        drop(receivers);
    }
}
