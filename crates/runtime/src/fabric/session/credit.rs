use super::{PeerSession, ASK_CREDIT_FLOOR, BULK_CREDIT_FLOOR, CREDIT_FLUSH};
use crate::fabric::codec::encoded_envelope_parts_len;
use crate::fabric::sync::atomic::{AtomicU32, Ordering};
use crate::fabric::types::{
    is_credit_floor_kind, EnvelopeParts, CREDIT_BATCH, INITIAL_CREDIT, KIND_PLACEMENT_VIEW,
    PLACEMENT_PROBE_PAYLOAD, PROBE_CREDIT_RESERVE,
};
use parking_lot::Mutex;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Notify;

struct CreditState {
    pending: AtomicU32,
    since: Mutex<Option<Instant>>,
    wake: Notify,
}

#[derive(Clone)]
pub(super) struct CreditReturn {
    state: Arc<CreditState>,
}

pub(super) struct CreditLease {
    state: Arc<CreditState>,
    shared: Option<Arc<()>>,
}

impl CreditState {
    fn release(&self, count: u32) {
        let mut since = self.since.lock();
        if self.pending.fetch_add(count, Ordering::AcqRel) == 0 {
            *since = Some(Instant::now());
        }
        drop(since);
        self.wake.notify_one();
    }
}

impl CreditReturn {
    pub(super) fn new() -> Self {
        Self {
            state: Arc::new(CreditState {
                pending: AtomicU32::new(0),
                since: Mutex::new(None),
                wake: Notify::new(),
            }),
        }
    }

    pub(super) fn lease(&self) -> CreditLease {
        CreditLease {
            state: self.state.clone(),
            shared: None,
        }
    }

    pub(super) fn release(&self, count: u32) {
        self.state.release(count);
    }

    pub(super) fn pending(&self) -> u32 {
        self.state.pending.load(Ordering::Acquire)
    }

    pub(super) fn take_due(&self) -> Option<u32> {
        let mut since = self.state.since.lock();
        let pending = self.pending();
        if pending == 0 {
            *since = None;
            return None;
        }
        let due = pending >= CREDIT_BATCH
            || since
                .as_ref()
                .is_none_or(|started| started.elapsed() >= CREDIT_FLUSH);
        if !due {
            return None;
        }
        let count = self.state.pending.swap(0, Ordering::AcqRel);
        if count > 0 {
            *since = (self.pending() > 0).then(Instant::now);
            Some(count)
        } else {
            None
        }
    }

    pub(super) fn wait(&self) -> Option<Duration> {
        if self.pending() == 0 {
            return None;
        }
        let elapsed = self
            .state
            .since
            .lock()
            .as_ref()
            .map(std::time::Instant::elapsed)?;
        Some(CREDIT_FLUSH.saturating_sub(elapsed))
    }

    pub(super) fn wake(&self) -> &Notify {
        &self.state.wake
    }
}

impl PeerSession {
    pub(super) fn add_credit(&self, count: u32) -> bool {
        self.outbound_credit.add(count)
    }

    pub(super) fn try_take_credit(&self, floor: u32) -> bool {
        self.outbound_credit.take(floor)
    }

    #[cfg(test)]
    pub(crate) fn grant_test_credit(&self, count: u32) {
        self.outbound_credit.grant_unbounded(count);
    }

    #[cfg(test)]
    pub(crate) fn take_test_credit(&self) -> bool {
        self.try_take_credit(0)
    }
}

/// 对端信用窗口：取用与归还共用一个原子量，取走与归还的条数守恒，`add` 按 `INITIAL_CREDIT` 封顶。
/// `restore` 是回滚路径，不做上限检查，与并发的归还帧叠加时窗口可能短暂超过 `INITIAL_CREDIT`。
pub(super) struct OutboundCredit {
    value: AtomicU32,
}

impl OutboundCredit {
    pub(super) fn new(value: u32) -> Self {
        Self {
            value: AtomicU32::new(value),
        }
    }

    pub(super) fn load(&self) -> u32 {
        self.value.load(Ordering::Acquire)
    }

    /// 窗口装不下时整次放弃，不做部分归还。
    pub(super) fn add(&self, count: u32) -> bool {
        let mut current = self.load();
        loop {
            let Some(next) = current.checked_add(count) else {
                return false;
            };
            if next > INITIAL_CREDIT {
                return false;
            }
            match self.value.compare_exchange_weak(
                current,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return true,
                Err(observed) => current = observed,
            }
        }
    }

    /// 归还一条已取走的信用：预留失败的滚回与 permit drop 都走这里。
    pub(super) fn restore(&self) {
        self.value.fetch_add(1, Ordering::Release);
    }

    pub(super) fn take(&self, floor: u32) -> bool {
        let mut current = self.load();
        loop {
            if current <= floor {
                return false;
            }
            match self.value.compare_exchange_weak(
                current,
                current - 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return true,
                Err(observed) => current = observed,
            }
        }
    }

    #[cfg(test)]
    pub(super) fn grant_unbounded(&self, count: u32) {
        self.value.fetch_add(count, Ordering::Release);
    }
}

/// 在途 ask 的信用要到对端 Reply 离开队列才归还，对端 handler 挂起时会一直占到调用方 deadline；
/// 因此 ask 帧另有地板（Resident release 也是 ask，同受此限），地板以下留给 Presence、Task 等 tell 控制帧。
pub(super) fn ask_charge(kind: u16, bytes: usize) -> (u32, usize) {
    let (floor, bytes) = outbound_charge(kind, bytes);
    (floor.max(ASK_CREDIT_FLOOR), bytes)
}

/// 洪泛类 kind 只能用地板以上的信用，耗尽后连 Presence 控制帧和 Resident 调用都会 Busy。
/// 最后一条信用留给放置探针且探针不计字节：它每 tick 一帧、固定 24 字节，与长 ask 或大帧争同一份额度而连续 Busy 时，对端 15 秒后会把这条 session 当作沉默拆掉。
pub(super) fn outbound_charge(kind: u16, bytes: usize) -> (u32, usize) {
    match kind {
        KIND_PLACEMENT_VIEW => (0, 0),
        kind if is_credit_floor_kind(kind) => (BULK_CREDIT_FLOOR, bytes),
        _ => (PROBE_CREDIT_RESERVE, bytes),
    }
}

/// 入站只对固定长度的探针帧免计字节，其他大小照常计费，对端不能借 kind 绕过预算。
pub(super) fn inbound_charge(envelope: &EnvelopeParts) -> usize {
    if envelope.kind == KIND_PLACEMENT_VIEW
        && envelope.metadata().is_empty()
        && envelope.payload.len() == PLACEMENT_PROBE_PAYLOAD
    {
        0
    } else {
        encoded_envelope_parts_len(envelope)
    }
}

impl CreditLease {
    /// 同一条信用由多方共同持有，最后一方释放时才归还。
    pub(super) fn share(&mut self) -> CreditLease {
        let shared = self.shared.get_or_insert_with(|| Arc::new(())).clone();
        CreditLease {
            state: self.state.clone(),
            shared: Some(shared),
        }
    }
}

impl Drop for CreditLease {
    fn drop(&mut self) {
        if self
            .shared
            .take()
            .is_some_and(|shared| Arc::into_inner(shared).is_none())
        {
            return;
        }
        self.state.release(1);
    }
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::OutboundCredit;
    use crate::fabric::types::INITIAL_CREDIT;
    use loom::sync::Arc;
    use loom::thread;

    /// 两方同时取用、一方添加并发：取走与添加的总量必须与窗口终值对得上，且不越过窗口上限。
    #[test]
    fn concurrent_takes_and_adds_are_conserved() {
        loom::model(|| {
            let credit = Arc::new(OutboundCredit::new(3));
            let taker = |floor: u32| {
                let credit = credit.clone();
                thread::spawn(move || credit.take(floor))
            };
            let (first, second) = (taker(0), taker(0));
            let adder = {
                let credit = credit.clone();
                thread::spawn(move || credit.add(2))
            };
            let first = u32::from(first.join().unwrap());
            let second = u32::from(second.join().unwrap());
            let added = u32::from(adder.join().unwrap()) * 2;
            let end = credit.load();
            assert_eq!(end, 3 + added - first - second);
            assert!(end <= INITIAL_CREDIT);
            while credit.take(0) {}
            assert_eq!(credit.load(), 0);
        });
    }

    /// 地板以下的信用不可取：取用者一直取到只剩 2 条就停，归还与取走的总量仍对得上。
    #[test]
    fn takes_stop_at_the_floor() {
        loom::model(|| {
            let credit = Arc::new(OutboundCredit::new(4));
            let taker = {
                let credit = credit.clone();
                thread::spawn(move || {
                    let mut taken = 0;
                    while credit.take(2) {
                        taken += 1;
                    }
                    taken
                })
            };
            let restorer = {
                let credit = credit.clone();
                thread::spawn(move || credit.restore())
            };
            let taken = taker.join().unwrap();
            restorer.join().unwrap();
            let end = credit.load();
            assert!(end >= 2);
            assert_eq!(end, 4 + 1 - taken);
        });
    }
}
