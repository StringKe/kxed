//! 接管门控 in-flight 的 key 集合：`route()` 与 `placement/claim.rs` 之间唯一的
//! 共享状态，只回答「这个 key 现在能不能安全激活」，从不安装 slot。

use super::ResidentKey;
use parking_lot::{Mutex, RwLock};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::time::Instant;

#[cfg(test)]
mod tests;

/// 一次握手结论绑定的放置代次。`epoch` 覆盖候选集变化；`lease_generation`
/// 覆盖「租约失效期间别的进程可能已经接管」这条 epoch 看不见的变化——冻结的
/// 进程恢复后视图指纹可以完全没变，只有租约代次能证明它缺席过。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ClaimStamp {
    pub epoch: u64,
    pub lease_generation: u64,
}

/// 接管门控（`placement/claim.rs`）进行状态；只在 `Absent -> Claiming` 转
/// 换期间存在。三个状态都带过期时间：没有它们，一个被 runtime 丢弃或内部
/// panic 的握手任务会让该 key 永久停在 `Pending`，冷激活再也不可能成功。
enum ClaimState {
    /// `round` 是本轮握手的编号；加了 TTL 之后同一个 key 可能同时存在两轮重
    /// 叠的握手任务，没有它，上一轮迟到的结论会覆盖新一轮的 in-flight。
    InFlight { round: u64, expires_at: Instant },
    /// 握手完成、等待同代次的下一次冷激活消费。
    Cleared {
        stamp: ClaimStamp,
        expires_at: Instant,
    },
    /// 已经放行给某一次 `route()`，slot 还没装好：并发冷激活在这段窗口里必须
    /// 拿到 `Pending` 而不是重新发起一轮握手。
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
    /// 本次调用是这个 key 的握手发起者，需要自行 spawn 后台任务；携带的轮次
    /// 必须原样传回 `mark_cleared` / `abandon`。
    Started(u64),
    /// 已有握手在跑，调用方不重复发起，只需要返回可重试错误。
    Pending,
    /// 有界容量已满。
    Full,
}

/// 接管门控 in-flight 的 key 集合（docs/RESIDENT.md 第 6 节）：有界，防止大量互不相关的
/// 冷 key 同时触发探测把并发 ask 打爆；容量与实例上限同阶，因为每个成功
/// 的 claim 最终都会消耗恰好一个实例名额。
pub(super) struct ClaimSet {
    entries: RwLock<HashMap<ResidentKey, ClaimState>>,
    capacity: usize,
    next_round: AtomicU64,
    /// 全表最早过期时间的下界，只在持有 `entries` 写锁时读写。满载时每次拒绝都
    /// 全表 retain 会把写锁占成 O(n)；下界未到就证明没有可回收项。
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
            // 陈旧或已经过期的占位与从未登记等价：原地改成新一轮 InFlight。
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

    /// 只有本轮仍然 `InFlight` 的条目才接受握手结论：`abandon` 或 TTL 过期之
    /// 后又被下一轮 `begin` 重新登记的 key 不能被上一轮迟到的结论覆盖。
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

    /// slot 已经装好，`Admitted` 占位完成使命。只摘 `Admitted`：此刻可能已经
    /// 有另一轮握手为同一个 key 登记了 `InFlight`，那条不属于本次调用。
    pub(super) fn finish(&self, key: &ResidentKey) {
        let mut entries = self.entries.write();
        if matches!(entries.get(key), Some(ClaimState::Admitted { .. })) {
            entries.remove(key);
        }
    }

    /// 只摘同一轮的 in-flight，理由与 `mark_cleared` 相同。
    pub(super) fn abandon(&self, key: &ResidentKey, round: u64) {
        let mut entries = self.entries.write();
        if matches!(entries.get(key), Some(ClaimState::InFlight { round: current, .. }) if *current == round)
        {
            entries.remove(key);
        }
    }

    /// watch loop 每 tick 调一次的周期清理；`route()` 只在预算打满时才做惰性
    /// 回收，不能指望冷 key 自己再被触达一次来释放占位。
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
