use super::{PeerSession, ASK_CREDIT_FLOOR, BULK_CREDIT_FLOOR, CREDIT_FLUSH};
use crate::codec::encoded_envelope_parts_len;
use crate::types::{
    is_credit_floor_kind, EnvelopeParts, CREDIT_BATCH, INITIAL_CREDIT, KIND_PLACEMENT_VIEW,
    PLACEMENT_PROBE_PAYLOAD, PROBE_CREDIT_RESERVE,
};
use parking_lot::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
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
        let mut current = self.outbound_credit.load(Ordering::Acquire);
        loop {
            let Some(next) = current.checked_add(count) else {
                return false;
            };
            if next > INITIAL_CREDIT {
                return false;
            }
            match self.outbound_credit.compare_exchange_weak(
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

    pub(super) fn try_take_credit(&self, floor: u32) -> bool {
        let mut current = self.outbound_credit.load(Ordering::Acquire);
        loop {
            if current <= floor {
                return false;
            }
            match self.outbound_credit.compare_exchange_weak(
                current,
                current - 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return true,
                Err(value) => current = value,
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn grant_test_credit(&self, count: u32) {
        self.outbound_credit.fetch_add(count, Ordering::Release);
    }

    #[cfg(test)]
    pub(crate) fn take_test_credit(&self) -> bool {
        self.try_take_credit(0)
    }
}

/// 在途 ask 的信用要到对端 Reply 离开队列才归还，对端 handler 挂起时会一直占到调用方 deadline；
/// 因此 ask 帧另有地板（Resident release 也是 ask，同受此限），地板以下留给 Presence、Task 等 tell 控制帧。
pub(super) fn ask_charge(kind: u16, bytes: usize) -> (u32, usize) {
    let (floor, bytes) = outbound_charge(kind, bytes);
    (floor.max(ASK_CREDIT_FLOOR), bytes)
}

/// 洪泛类 kind 只能用地板以上的信用，耗尽后连 Presence 控制帧和 Resident 调用都会 Busy。
/// 最后一条信用留给放置探针且探针不计字节：它每 tick 一帧、固定 24 字节，与长 ask 或大帧
/// 争同一份额度而连续 Busy 时，对端 15 秒后会把这条 session 当作沉默拆掉。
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
