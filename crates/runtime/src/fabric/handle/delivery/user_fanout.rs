use crate::fabric::budget::{LeaseBudget, LeasePermit};
use crate::fabric::sync::atomic::{AtomicUsize, Ordering};
use crate::fabric::sync::Mutex;
use crate::fabric::types::{Uid, INITIAL_CREDIT};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// 无 route uid 在窗口内最多触发的收敛扇出次数，超出后短路成 NoRoute，直到窗口结束。
pub(in crate::fabric::handle) const FANOUT_BURST: u32 = 4;
const FANOUT_WINDOW: Duration = Duration::from_secs(1);
const TRACKED_UIDS: usize = 4096;
/// 表满时两次全表清扫的最小间隔：表满期间锁内 O(TRACKED_UIDS) 的清扫每个间隔至多一次。
const SWEEP_INTERVAL: Duration = Duration::from_millis(250);
/// 同时在途的 acked 收敛扇出上限：每个占 N-1 个 ack 槽，16 × 31 不超过槽位表的一半。
pub(in crate::fabric::handle) const ACKED_IN_FLIGHT: usize = 16;

struct Window {
    started: Instant,
    count: u32,
}

#[derive(Default)]
struct Windows {
    by_uid: HashMap<Uid, Window>,
    overflow: Option<Window>,
    swept_at: Option<Instant>,
    #[cfg(test)]
    sweeps: usize,
}

/// 离线用户的推送是稳态，不是 bind 到 Presence Put 传播之间的短窗口，按 uid 限制扇出频率才能不让每条推送都放大成 N-1 帧。
pub(in crate::fabric::handle) struct UserFanout {
    windows: Mutex<Windows>,
    acked: LeaseBudget,
}

impl UserFanout {
    pub(in crate::fabric::handle) fn new() -> Self {
        Self {
            windows: Mutex::new(Windows::default()),
            acked: LeaseBudget::new(ACKED_IN_FLIGHT),
        }
    }

    /// 表满的新 uid 共用一个信用窗口，避免高基数离线推送绕过单 uid 限流。
    pub(in crate::fabric::handle) fn allow_fanout(&self, uid: &Uid) -> bool {
        self.allow_fanout_at(uid, Instant::now())
    }

    fn allow_fanout_at(&self, uid: &Uid, now: Instant) -> bool {
        let mut guard = self.windows.lock();
        let windows = &mut *guard;
        if let Some(window) = windows.by_uid.get_mut(uid) {
            if now.saturating_duration_since(window.started) >= FANOUT_WINDOW {
                *window = Window {
                    started: now,
                    count: 1,
                };
                return true;
            }
            if window.count >= FANOUT_BURST {
                return false;
            }
            window.count += 1;
            return true;
        }
        if windows.by_uid.len() >= TRACKED_UIDS {
            let sweep_due = windows
                .swept_at
                .is_none_or(|swept| now.saturating_duration_since(swept) >= SWEEP_INTERVAL);
            if sweep_due {
                windows.swept_at = Some(now);
                #[cfg(test)]
                {
                    windows.sweeps += 1;
                }
                windows.by_uid.retain(|_, window| {
                    now.saturating_duration_since(window.started) < FANOUT_WINDOW
                });
            }
            if windows.by_uid.len() >= TRACKED_UIDS {
                let overflow = windows.overflow.get_or_insert(Window {
                    started: now,
                    count: 0,
                });
                if now.saturating_duration_since(overflow.started) >= FANOUT_WINDOW {
                    *overflow = Window {
                        started: now,
                        count: 0,
                    };
                }
                if overflow.count >= INITIAL_CREDIT {
                    return false;
                }
                overflow.count += 1;
                return true;
            }
        }
        if windows.by_uid.len() < TRACKED_UIDS {
            windows.by_uid.insert(
                uid.clone(),
                Window {
                    started: now,
                    count: 1,
                },
            );
        }
        true
    }

    pub(in crate::fabric::handle) fn try_acked(&self) -> Option<LeasePermit> {
        self.acked.try_acquire(1)
    }
}

/// 一次 acked 收敛扇出全部候选都回 NoRoute 的时间。窗口内被抑制的推送凭它报 NoRoute，没有它只能报 Busy：未确认的抑制不能让调用方当成「用户不在」丢弃。Presence Put 到达即清除。
#[derive(Default)]
pub(crate) struct NoRouteConfirmations {
    by_uid: Mutex<HashMap<Uid, Instant>>,
    len: AtomicUsize,
}

impl NoRouteConfirmations {
    pub(in crate::fabric::handle) fn record(&self, uid: &Uid) {
        self.record_at(uid, Instant::now());
    }

    /// 表满且清不出过期项时不记录：缺记录只会让抑制报 Busy，不会误报 NoRoute。
    fn record_at(&self, uid: &Uid, now: Instant) {
        let mut by_uid = self.by_uid.lock();
        if by_uid.len() >= TRACKED_UIDS && !by_uid.contains_key(uid) {
            by_uid.retain(|_, at| now.saturating_duration_since(*at) < FANOUT_WINDOW);
            if by_uid.len() >= TRACKED_UIDS {
                return;
            }
        }
        by_uid.insert(uid.clone(), now);
        self.len.store(by_uid.len(), Ordering::Release);
    }

    pub(in crate::fabric::handle) fn confirmed(&self, uid: &Uid) -> bool {
        self.confirmed_at(uid, Instant::now())
    }

    fn confirmed_at(&self, uid: &Uid, now: Instant) -> bool {
        if self.len.load(Ordering::Acquire) == 0 {
            return false;
        }
        self.by_uid
            .lock()
            .get(uid)
            .is_some_and(|at| now.saturating_duration_since(*at) < FANOUT_WINDOW)
    }

    /// Presence 写路径上调用：表空时只读一次原子计数，不取锁。
    pub(crate) fn clear(&self, uid: &Uid) {
        if self.len.load(Ordering::Acquire) == 0 {
            return;
        }
        let mut by_uid = self.by_uid.lock();
        if by_uid.remove(uid).is_some() {
            self.len.store(by_uid.len(), Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::Bytes;

    fn uid(name: &'static str) -> Uid {
        Uid(Bytes::from_static(name.as_bytes()))
    }

    #[test]
    fn fanout_is_limited_per_uid_and_recovers_after_the_window() {
        let fanout = UserFanout::new();
        let now = Instant::now();
        let offline = uid("offline");
        for _ in 0..FANOUT_BURST {
            assert!(fanout.allow_fanout_at(&offline, now));
        }
        assert!(!fanout.allow_fanout_at(&offline, now));
        assert!(fanout.allow_fanout_at(&uid("other"), now));
        assert!(fanout.allow_fanout_at(&offline, now + FANOUT_WINDOW));
    }

    #[test]
    fn a_full_table_is_swept_at_most_once_per_interval() {
        let fanout = UserFanout::new();
        let now = Instant::now();
        for index in 0..TRACKED_UIDS {
            assert!(fanout.allow_fanout_at(&Uid(Bytes::from(format!("uid-{index}"))), now));
        }
        let newcomer = uid("newcomer");
        for index in 0..INITIAL_CREDIT {
            assert!(fanout.allow_fanout_at(&Uid(Bytes::from(format!("overflow-{index}"))), now));
        }
        assert!(!fanout.allow_fanout_at(&newcomer, now));
        let tracked = uid("uid-0");
        for _ in 1..FANOUT_BURST {
            assert!(fanout.allow_fanout_at(&tracked, now));
        }
        assert!(!fanout.allow_fanout_at(&tracked, now));
        assert_eq!(fanout.windows.lock().sweeps, 1);
        assert!(!fanout.allow_fanout_at(&newcomer, now + SWEEP_INTERVAL / 2));
        assert_eq!(fanout.windows.lock().sweeps, 1);

        assert!(fanout.allow_fanout_at(&newcomer, now + FANOUT_WINDOW));
        let windows = fanout.windows.lock();
        assert_eq!(windows.sweeps, 2);
        assert_eq!(windows.by_uid.len(), 1);
        assert!(windows.by_uid.contains_key(&newcomer));
    }

    #[test]
    fn overflow_credit_recovers_even_when_the_table_stays_full() {
        let fanout = UserFanout::new();
        let now = Instant::now();
        for index in 0..TRACKED_UIDS {
            assert!(fanout.allow_fanout_at(&Uid(Bytes::from(format!("uid-{index}"))), now));
        }
        let newcomer = uid("newcomer");
        for _ in 0..INITIAL_CREDIT {
            assert!(fanout.allow_fanout_at(&newcomer, now));
        }
        assert!(!fanout.allow_fanout_at(&newcomer, now));
        let later = now + FANOUT_WINDOW;
        for index in 0..TRACKED_UIDS {
            assert!(fanout.allow_fanout_at(&Uid(Bytes::from(format!("uid-{index}"))), later));
        }
        for _ in 0..INITIAL_CREDIT {
            assert!(fanout.allow_fanout_at(&newcomer, later));
        }
        assert!(!fanout.allow_fanout_at(&newcomer, later));
        assert_eq!(fanout.windows.lock().by_uid.len(), TRACKED_UIDS);
    }

    #[test]
    fn a_no_route_confirmation_holds_only_for_the_fanout_window() {
        let confirmations = NoRouteConfirmations::default();
        let now = Instant::now();
        let offline = uid("offline");
        assert!(!confirmations.confirmed_at(&offline, now));
        confirmations.record_at(&offline, now);
        assert!(confirmations.confirmed_at(&offline, now + FANOUT_WINDOW / 2));
        assert!(!confirmations.confirmed_at(&uid("other"), now));
        assert!(!confirmations.confirmed_at(&offline, now + FANOUT_WINDOW));
    }

    #[test]
    fn a_presence_put_clears_the_confirmation() {
        let confirmations = NoRouteConfirmations::default();
        let now = Instant::now();
        let (offline, other) = (uid("offline"), uid("other"));
        confirmations.record_at(&offline, now);
        confirmations.record_at(&other, now);
        confirmations.clear(&offline);
        assert!(!confirmations.confirmed_at(&offline, now));
        assert!(confirmations.confirmed_at(&other, now));
        confirmations.clear(&other);
        assert_eq!(confirmations.len.load(Ordering::Acquire), 0);
    }

    #[test]
    fn a_full_confirmation_table_drops_new_records_until_entries_expire() {
        let confirmations = NoRouteConfirmations::default();
        let now = Instant::now();
        for index in 0..TRACKED_UIDS {
            confirmations.record_at(&Uid(Bytes::from(format!("uid-{index}"))), now);
        }
        let newcomer = uid("newcomer");
        confirmations.record_at(&newcomer, now);
        assert!(!confirmations.confirmed_at(&newcomer, now));
        confirmations.record_at(&newcomer, now + FANOUT_WINDOW);
        assert!(confirmations.confirmed_at(&newcomer, now + FANOUT_WINDOW));
        assert_eq!(confirmations.len.load(Ordering::Acquire), 1);
    }

    #[test]
    fn acked_fanouts_in_flight_are_bounded_and_released_on_drop() {
        let fanout = UserFanout::new();
        let held: Vec<_> = (0..ACKED_IN_FLIGHT)
            .map(|_| fanout.try_acked().unwrap())
            .collect();
        assert!(fanout.try_acked().is_none());
        drop(held);
        assert!(fanout.try_acked().is_some());
    }
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::NoRouteConfirmations;
    use crate::fabric::sync::atomic::Ordering;
    use crate::fabric::types::Uid;
    use bytes::Bytes;
    use loom::sync::Arc;
    use loom::thread;
    use std::time::Instant;

    /// 记账与清除并发时原子长度与表一致：`len` 只在锁内随表更新，若在锁外更新则 `record` 与 `clear` 交错会使长度偏离实际表项数。
    #[test]
    fn the_counted_length_matches_the_table_under_concurrent_record_and_clear() {
        loom::model(|| {
            let confirmations = Arc::new(NoRouteConfirmations::default());
            let now = Instant::now();
            let uid = Uid(Bytes::from_static(b"contended"));
            let recorder = {
                let confirmations = confirmations.clone();
                let uid = uid.clone();
                thread::spawn(move || confirmations.record_at(&uid, now))
            };
            let clearer = {
                let confirmations = confirmations.clone();
                thread::spawn(move || confirmations.clear(&uid))
            };
            recorder.join().unwrap();
            clearer.join().unwrap();
            assert_eq!(
                confirmations.len.load(Ordering::Acquire),
                confirmations.by_uid.lock().len()
            );
        });
    }
}
