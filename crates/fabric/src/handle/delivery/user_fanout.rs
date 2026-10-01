use crate::types::Uid;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 无 route uid 在窗口内最多触发的收敛扇出次数，超出后短路成 NoRoute，直到窗口结束。
pub(in crate::handle) const FANOUT_BURST: u32 = 4;
const FANOUT_WINDOW: Duration = Duration::from_secs(1);
const TRACKED_UIDS: usize = 4096;
/// 表满时两次全表清扫的最小间隔：表满期间锁内 O(TRACKED_UIDS) 的清扫每个间隔至多一次。
const SWEEP_INTERVAL: Duration = Duration::from_millis(250);
/// 同时在途的 acked 收敛扇出上限：每个占 N-1 个 ack 槽，16 × 31 不超过槽位表的一半。
pub(in crate::handle) const ACKED_IN_FLIGHT: usize = 16;

struct Window {
    started: Instant,
    count: u32,
}

#[derive(Default)]
struct Windows {
    by_uid: HashMap<Uid, Window>,
    swept_at: Option<Instant>,
    #[cfg(test)]
    sweeps: usize,
}

/// 离线用户的推送是稳态，不是 bind 到 Presence Put 传播之间的短窗口，
/// 按 uid 限制扇出频率才能不让每条推送都放大成 N-1 帧。
pub(in crate::handle) struct UserFanout {
    windows: Mutex<Windows>,
    acked: Arc<AtomicUsize>,
}

pub(in crate::handle) struct AckedFanoutLease(Arc<AtomicUsize>);

impl UserFanout {
    pub(in crate::handle) fn new() -> Self {
        Self {
            windows: Mutex::new(Windows::default()),
            acked: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// 表满且清不出过期项时放行而不记录：宁可多扇出，也不丢 bind 窗口内新用户的推送。
    pub(in crate::handle) fn allow_fanout(&self, uid: &Uid) -> bool {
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
            if !sweep_due {
                return true;
            }
            windows.swept_at = Some(now);
            #[cfg(test)]
            {
                windows.sweeps += 1;
            }
            windows
                .by_uid
                .retain(|_, window| now.saturating_duration_since(window.started) < FANOUT_WINDOW);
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

    pub(in crate::handle) fn try_acked(&self) -> Option<AckedFanoutLease> {
        self.acked
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                (current < ACKED_IN_FLIGHT).then_some(current + 1)
            })
            .ok()
            .map(|_| AckedFanoutLease(self.acked.clone()))
    }
}

impl Drop for AckedFanoutLease {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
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
        for _ in 0..100_000 {
            assert!(fanout.allow_fanout_at(&newcomer, now));
        }
        assert_eq!(fanout.windows.lock().sweeps, 1);
        assert!(fanout.allow_fanout_at(&newcomer, now + SWEEP_INTERVAL / 2));
        assert_eq!(fanout.windows.lock().sweeps, 1);

        assert!(fanout.allow_fanout_at(&newcomer, now + FANOUT_WINDOW));
        let windows = fanout.windows.lock();
        assert_eq!(windows.sweeps, 2);
        assert_eq!(windows.by_uid.len(), 1);
        assert!(windows.by_uid.contains_key(&newcomer));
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
