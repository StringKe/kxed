use super::super::delivery::EffectDelivery;
use super::super::RuntimeInner;
use super::replay::{PushReplay, PushReplayRing, DEFAULT_PUSH_REPLAY_CAPACITY};
use super::SessionState;
use crate::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use crate::{Assets, Effect};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;

/// 一条推送仍在 session 通道里或正被 receiver 处理时占用的字节；tokio broadcast 在最后一个 receiver 读走或槽位被覆盖时释放通道里的值，最后一份 clone 释放时字节归还预算。
#[cfg_attr(not(kxed_loom), derive(Debug))]
struct PushCharge {
    retained: Arc<AtomicUsize>,
    bytes: usize,
}

impl Drop for PushCharge {
    fn drop(&mut self) {
        release_push_bytes(&self.retained, self.bytes);
    }
}

#[cfg(kxed_loom)]
impl std::fmt::Debug for PushCharge {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PushCharge")
            .field("bytes", &self.bytes)
            .finish()
    }
}

/// 空通道总接纳一条，单条最大的推送不会被永远拒绝。比较与加计数必须一步完成：两个并发推送不能都把自己当作空通道里的第一条，叠加后越过上限。
fn reserve_push_bytes(retained: &AtomicUsize, bytes: usize, max_bytes: usize) -> bool {
    let mut current = retained.load(Ordering::Acquire);
    loop {
        let total = current.saturating_add(bytes);
        if current != 0 && total > max_bytes {
            return false;
        }
        match retained.compare_exchange_weak(current, total, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return true,
            Err(observed) => current = observed,
        }
    }
}

fn release_push_bytes(retained: &AtomicUsize, bytes: usize) {
    retained.fetch_sub(bytes, Ordering::AcqRel);
}

#[derive(Clone, Debug)]
pub struct SessionPush {
    seq: u64,
    pages: HashSet<String>,
    delivery: Option<Arc<EffectDelivery>>,
    /// publish 整页渲染时的 page revision：送达前有命令推进过它，这份 HTML 已过时，按送达时的状态重渲染。
    rendered_at: Option<u64>,
    _charge: Option<Arc<PushCharge>>,
}

impl SessionPush {
    /// 落后标记：没有投递内容，只让本页连接回一帧 `topic_lagged`，客户端重拉整页。
    pub(in crate::runtime) fn lagged(seq: u64, pages: HashSet<String>) -> Self {
        Self {
            seq,
            pages,
            delivery: None,
            rendered_at: None,
            _charge: None,
        }
    }

    #[cfg(test)]
    pub(super) fn for_replay_test(
        seq: u64,
        pages: HashSet<String>,
        delivery: Option<Arc<EffectDelivery>>,
    ) -> Self {
        Self {
            seq,
            pages,
            delivery,
            rendered_at: None,
            _charge: None,
        }
    }

    /// 脱离实时通道字节预算的副本，供回放环保存而不阻塞通道预算归还。
    fn detached_for_replay(&self) -> Self {
        Self {
            seq: self.seq,
            pages: self.pages.clone(),
            delivery: self.delivery.clone(),
            rendered_at: self.rendered_at,
            _charge: None,
        }
    }

    pub fn seq(&self) -> u64 {
        self.seq
    }

    pub(in crate::runtime) fn rendered_at(&self) -> Option<u64> {
        self.rendered_at
    }

    pub fn applies_to(&self, page: &str) -> bool {
        self.pages.contains(page)
    }

    /// 落后标记：session 推送字节预算已满，这条推送没有进入通道，宿主按通道 lagging 处理。
    pub fn is_lagged(&self) -> bool {
        self.delivery.is_none()
    }

    pub fn delivery(&self) -> Option<&Arc<EffectDelivery>> {
        self.delivery.as_ref()
    }

    pub fn effect(&self) -> Option<Effect> {
        self.delivery
            .as_ref()
            .map(|delivery| delivery.effect.clone())
    }

    pub fn assets(&self) -> Option<&Assets> {
        self.delivery.as_ref().map(|delivery| &delivery.assets)
    }
}

/// session 的推送通道、递增序号、有界回放环与字节预算；可克隆出 sessions 锁外使用。
#[derive(Clone)]
pub(in crate::runtime) struct PushChannel {
    pub(in crate::runtime) sender: broadcast::Sender<SessionPush>,
    /// 通道里尚未释放的推送字节，上限是 `max_session_push_bytes`。
    pub(in crate::runtime) retained: Arc<AtomicUsize>,
    next_seq: Arc<AtomicU64>,
    replay: Arc<Mutex<PushReplayRing>>,
}

impl SessionState {
    pub(in crate::runtime) fn send_push(
        &self,
        inner: &RuntimeInner,
        pages: HashSet<String>,
        delivery: Arc<EffectDelivery>,
        bytes: usize,
    ) -> bool {
        self.channel.send_push(inner, pages, delivery, bytes)
    }
}

impl PushChannel {
    pub(in crate::runtime) fn new(capacity: usize) -> Self {
        let (sender, _) = broadcast::channel(capacity);
        Self {
            sender,
            retained: Arc::default(),
            next_seq: Arc::new(AtomicU64::new(1)),
            replay: Arc::new(Mutex::new(PushReplayRing::new(
                DEFAULT_PUSH_REPLAY_CAPACITY,
            ))),
        }
    }

    pub(in crate::runtime) fn replay_since(&self, last_seq: u64, page: &str) -> PushReplay {
        self.replay
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replay_since(last_seq, page)
    }

    pub(in crate::runtime) fn latest_seq(&self) -> u64 {
        self.replay
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .latest_seq()
    }

    pub(in crate::runtime) fn send_lagged(&self, pages: HashSet<String>) {
        let seq = self.next_seq.fetch_add(1, Ordering::AcqRel);
        let push = SessionPush::lagged(seq, pages);
        self.record_and_broadcast(push);
    }

    fn record_and_broadcast(&self, push: SessionPush) {
        self.replay
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .record(push.detached_for_replay());
        let _ = self.sender.send(push);
    }

    /// 返回这条推送是否进入了通道。预算按通道里尚未释放的字节计，空通道总接纳一条，单条最大的推送不会被永远拒绝；超出时改发落后标记。
    pub(in crate::runtime) fn send_push(
        &self,
        inner: &RuntimeInner,
        pages: HashSet<String>,
        delivery: Arc<EffectDelivery>,
        bytes: usize,
    ) -> bool {
        self.send_rendered(inner, pages, delivery, bytes, None)
    }

    /// `rendered_at` 只由 publish 的整页渲染带上，其余推送的内容与 page revision 无关。
    pub(in crate::runtime) fn send_rendered(
        &self,
        inner: &RuntimeInner,
        pages: HashSet<String>,
        delivery: Arc<EffectDelivery>,
        bytes: usize,
        rendered_at: Option<u64>,
    ) -> bool {
        let seq = self.next_seq.fetch_add(1, Ordering::AcqRel);
        if !reserve_push_bytes(&self.retained, bytes, inner.config.max_session_push_bytes) {
            inner
                .counters
                .session_push_lag_total
                .fetch_add(1, Ordering::Relaxed);
            self.record_and_broadcast(SessionPush::lagged(seq, pages));
            return false;
        }
        let charge = PushCharge {
            retained: Arc::clone(&self.retained),
            bytes,
        };
        let push = SessionPush {
            seq,
            pages,
            delivery: Some(delivery),
            rendered_at,
            _charge: Some(Arc::new(charge)),
        };
        self.record_and_broadcast(push);
        true
    }
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::{release_push_bytes, reserve_push_bytes};
    use crate::sync::atomic::{AtomicUsize, Ordering};
    use loom::sync::Arc;
    use loom::thread;

    /// 两个并发推送不能都从空通道出发各记一份字节：两边都预留过之后只有一方成功，已记入的字节从不超过上限，全部归还后回到 0。
    #[test]
    fn concurrent_pushes_share_one_byte_budget() {
        loom::model(|| {
            let retained = Arc::new(AtomicUsize::new(0));
            let attempts = Arc::new(AtomicUsize::new(0));
            let workers: Vec<_> = (0..2)
                .map(|_| {
                    let retained = Arc::clone(&retained);
                    let attempts = Arc::clone(&attempts);
                    thread::spawn(move || {
                        let granted = reserve_push_bytes(&retained, 8, 8);
                        // 两边都预留过之前不归还：否则先成功的一方释放后另一方还能再占一份，测不到「同一个空通道只能被一方当成第一条」。
                        attempts.fetch_add(1, Ordering::AcqRel);
                        while attempts.load(Ordering::Acquire) < 2 {
                            thread::yield_now();
                        }
                        if granted {
                            assert!(retained.load(Ordering::Acquire) <= 8);
                            release_push_bytes(&retained, 8);
                        }
                        granted
                    })
                })
                .collect();
            let granted: Vec<bool> = workers
                .into_iter()
                .map(|worker| worker.join().unwrap())
                .collect();
            assert_eq!(
                granted.iter().filter(|granted| **granted).count(),
                1,
                "{granted:?}"
            );
            assert_eq!(retained.load(Ordering::Acquire), 0);
        });
    }
}
