//! 进行中的冷激活接管门控集合，跟踪各 key 的握手轮次与有界过期状态。

use super::ResidentKey;
use parking_lot::{Mutex, RwLock};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::time::Instant;

#[cfg(test)]
mod tests;

/// 单次握手结论绑定的放置代次：同时比对视图 `epoch` 与租约 `lease_generation` 以识别成员变更及进程冻结恢复。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ClaimStamp {
    pub epoch: u64,
    pub lease_generation: u64,
}

/// 单个冷激活 key 的门控状态，均附带过期时刻以防异常中断的握手永久阻塞后续激活。
enum ClaimState {
    /// 正在执行后台释放握手；`round` 区分前后重叠的握手轮次以隔离迟到结果。
    InFlight { round: u64, expires_at: Instant },
    /// 握手已完成，等待同代次的下一次 `route()` 消费放行。
    Cleared {
        stamp: ClaimStamp,
        expires_at: Instant,
    },
    /// 已放行给单次 `route()` 且本地 slot 尚未落表，并发调用在此窗口内返回 `Pending`。
    Admitted { expires_at: Instant },
}

impl ClaimState {
    fn live(&self, now: Instant) -> bool {
        match self {
            ClaimState::InFlight { expires_at, .. }
            | ClaimState::Cleared { expires_at, .. }
            | ClaimState::Admitted { expires_at } => now < *expires_at,
        }
    }

    fn expires_at(&self) -> Instant {
        match self {
            ClaimState::InFlight { expires_at, .. }
            | ClaimState::Cleared { expires_at, .. }
            | ClaimState::Admitted { expires_at } => *expires_at,
        }
    }
}

/// `route()` 调用 [`ClaimSet::begin`] 之后要做的事。
pub(crate) enum ClaimAdmission {
    /// 无需（或已经完成）握手，调用方直接继续 reserve+spawn。
    Proceed,
    /// 本次调用成为该 key 的握手发起者，须派生后台握手任务并在完成时将轮次号原样传回 `mark_cleared` 或 `abandon`。
    Started(u64),
    /// 已有握手在跑，调用方不重复发起，只需要返回可重试错误。
    Pending,
    /// 有界容量已满。
    Full,
}

/// 冷激活接管门控的在途集合：容量与实例上限同阶，防止大量冷 key 并发发起释放询问耗尽对端流控信用。
pub(super) struct ClaimSet {
    entries: RwLock<HashMap<ResidentKey, ClaimState>>,
    capacity: usize,
    next_round: AtomicU64,
    /// 全表最早过期时刻下界（在 `entries` 写锁下维护），下界未到时满载拒绝可直接跳过 `O(n)` 全表扫描。
    earliest_expiry: Mutex<Option<Instant>>,
    #[cfg(test)]
    scans: AtomicU64,
}

impl ClaimSet {
    pub(super) fn new(capacity: usize) -> Self {
        Self {
            entries: RwLock::new(HashMap::new()),
            capacity,
            next_round: AtomicU64::new(1),
            earliest_expiry: Mutex::new(None),
            #[cfg(test)]
            scans: AtomicU64::new(0),
        }
    }

    fn note_expiry(&self, expires_at: Instant) {
        let mut earliest = self.earliest_expiry.lock();
        if earliest.is_none_or(|current| expires_at < current) {
            *earliest = Some(expires_at);
        }
    }

    /// 回收过期占位并重算下界；下界未到时直接跳过。
    fn reclaim(&self, entries: &mut HashMap<ResidentKey, ClaimState>, now: Instant) {
        let mut earliest = self.earliest_expiry.lock();
        if earliest.is_some_and(|bound| now < bound) {
            return;
        }
        #[cfg(test)]
        self.scans.fetch_add(1, Ordering::Relaxed);
        entries.retain(|_, state| state.live(now));
        *earliest = entries.values().map(ClaimState::expires_at).min();
    }

    pub(super) fn begin(
        &self,
        key: &ResidentKey,
        stamp: ClaimStamp,
        now: Instant,
        ttl: Duration,
    ) -> ClaimAdmission {
        let mut entries = self.entries.write();
        match entries.get(key) {
            Some(ClaimState::Cleared {
                stamp: cleared,
                expires_at,
            }) if *cleared == stamp && now < *expires_at => {
                self.note_expiry(now + ttl);
                entries.insert(
                    key.clone(),
                    ClaimState::Admitted {
                        expires_at: now + ttl,
                    },
                );
                ClaimAdmission::Proceed
            }
            Some(ClaimState::InFlight { expires_at, .. }) if now < *expires_at => {
                ClaimAdmission::Pending
            }
            Some(ClaimState::Admitted { expires_at }) if now < *expires_at => {
                ClaimAdmission::Pending
            }
            // 失期或已过期的占位与从未登记等价：原地改成新一轮 InFlight。
            Some(_) => self.start(&mut entries, key, now, ttl),
            None => {
                if entries.len() >= self.capacity {
                    self.reclaim(&mut entries, now);
                }
                if entries.len() >= self.capacity {
                    return ClaimAdmission::Full;
                }
                self.start(&mut entries, key, now, ttl)
            }
        }
    }

    fn start(
        &self,
        entries: &mut HashMap<ResidentKey, ClaimState>,
        key: &ResidentKey,
        now: Instant,
        ttl: Duration,
    ) -> ClaimAdmission {
        let round = self.next_round.fetch_add(1, Ordering::Relaxed);
        self.note_expiry(now + ttl);
        entries.insert(
            key.clone(),
            ClaimState::InFlight {
                round,
                expires_at: now + ttl,
            },
        );
        ClaimAdmission::Started(round)
    }

    /// 仅当同轮次 `InFlight` 条目仍在表内时写入 `Cleared`，防止过期或放弃后重开的新一轮握手被迟到结果覆盖。
    pub(super) fn mark_cleared(
        &self,
        key: &ResidentKey,
        round: u64,
        stamp: ClaimStamp,
        expires_at: Instant,
    ) {
        let mut entries = self.entries.write();
        if let Some(state) = entries.get_mut(key) {
            if matches!(state, ClaimState::InFlight { round: current, .. } if *current == round) {
                *state = ClaimState::Cleared { stamp, expires_at };
                self.note_expiry(expires_at);
            }
        }
    }

    /// 本地槽位落表后移除 `Admitted` 占位；若表内已是新一轮 `InFlight` 则保留不动。
    pub(super) fn finish(&self, key: &ResidentKey) {
        let mut entries = self.entries.write();
        if matches!(entries.get(key), Some(ClaimState::Admitted { .. })) {
            entries.remove(key);
        }
    }

    /// 仅移除同轮次的 `InFlight` 占位，防止误删后续轮次。
    pub(super) fn abandon(&self, key: &ResidentKey, round: u64) {
        let mut entries = self.entries.write();
        if matches!(entries.get(key), Some(ClaimState::InFlight { round: current, .. }) if *current == round)
        {
            entries.remove(key);
        }
    }

    /// 由放置监控循环按周期调用，主动清理无人再次访问的过期冷 key 占位。
    pub(super) fn sweep(&self, now: Instant) {
        let mut entries = self.entries.write();
        if entries.is_empty() {
            return;
        }
        self.reclaim(&mut entries, now);
    }

    #[cfg(test)]
    pub(super) fn scans(&self) -> u64 {
        self.scans.load(Ordering::Relaxed)
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.entries.read().len()
    }
}
