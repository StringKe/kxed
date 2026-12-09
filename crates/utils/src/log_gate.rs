//! 日志限频与告警降噪窗口：同一类告警每个时间窗口仅放行一条，窗口内其余累加 `suppressed` 并在下一次放行时带出。

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Mutex as StdMutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(kxed_loom)]
use loom::sync::atomic::{AtomicU64, Ordering};
#[cfg(not(kxed_loom))]
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(kxed_loom)]
type TurnLock = loom::sync::Mutex<()>;
#[cfg(not(kxed_loom))]
type TurnLock = std::sync::Mutex<()>;

/// 默认日志限频窗口（10 秒）。
pub const DEFAULT_LOG_WINDOW: Duration = Duration::from_secs(10);

/// 默认告警降噪窗口（60 秒）。
pub const DEFAULT_WARN_WINDOW: Duration = Duration::from_secs(60);

/// 单槽限频窗口的纯状态（无内部锁），供已持有外部互斥锁的结构复用。
#[derive(Clone, Copy, Debug, Default)]
pub struct WindowState {
    last: Option<Instant>,
    suppressed: u64,
}

impl WindowState {
    /// 构造空状态。
    pub const fn new() -> Self {
        Self {
            last: None,
            suppressed: 0,
        }
    }

    /// 放行时返回窗口内被压制的条数；窗口内压制时返回 `None`。
    pub fn admit(&mut self, interval: Duration, now: Instant) -> Option<u64> {
        self.admit_forced(interval, now, false)
    }

    /// 同 [`Self::admit`]，`force` 为 `true` 时无视窗口立即放行并重置计时。
    pub fn admit_forced(&mut self, interval: Duration, now: Instant, force: bool) -> Option<u64> {
        let quiet = self
            .last
            .is_some_and(|last| now.saturating_duration_since(last) < interval);
        if quiet && !force {
            self.suppressed += 1;
            return None;
        }
        self.last = Some(now);
        Some(std::mem::take(&mut self.suppressed))
    }
}

/// 单槽日志限频窗口：支持 `static` 常量初始化，每个时间窗口放行一条并携带被压制的条数。
pub struct LogWindow {
    interval: Duration,
    state: StdMutex<WindowState>,
}

impl LogWindow {
    /// 以指定时间窗口构造限频器。
    pub const fn new(interval: Duration) -> Self {
        Self {
            interval,
            state: StdMutex::new(WindowState::new()),
        }
    }

    /// 使用默认 10 秒窗口构造限频器。
    pub const fn default_window() -> Self {
        Self::new(DEFAULT_LOG_WINDOW)
    }

    /// 以调用方提供的 `now` 判定是否放行；放行时返回窗口内被压制的条数。
    pub fn admit(&self, now: Instant) -> Option<u64> {
        self.admit_forced(now, false)
    }

    /// 以当前单调时钟判定是否放行。
    pub fn admit_now(&self) -> Option<u64> {
        self.admit(Instant::now())
    }

    /// `force` 为 `true` 时立即放行并重置窗口。
    pub fn admit_forced(&self, now: Instant, force: bool) -> Option<u64> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.admit_forced(self.interval, now, force)
    }
}

impl Default for LogWindow {
    fn default() -> Self {
        Self::default_window()
    }
}

/// 按有限 key 集合分桶的日志限频窗口：单个 key 持续出错不会挤掉其他 key 的日志。
pub struct KeyedLogWindow<K> {
    interval: Duration,
    states: StdMutex<HashMap<K, WindowState>>,
}

impl<K: Eq + Hash> KeyedLogWindow<K> {
    /// 以指定窗口构造分桶限频器。
    pub fn new(interval: Duration) -> Self {
        Self {
            interval,
            states: StdMutex::new(HashMap::new()),
        }
    }

    /// 使用默认 10 秒窗口构造分桶限频器。
    pub fn default_window() -> Self {
        Self::new(DEFAULT_LOG_WINDOW)
    }

    /// 放行时返回该 key 上一窗口内被压制的条数，压制时返回 `None`。
    pub fn admit(&self, key: K, now: Instant) -> Option<u64> {
        let mut states = self.states.lock().unwrap_or_else(PoisonError::into_inner);
        states.entry(key).or_default().admit(self.interval, now)
    }
}

impl KeyedLogWindow<Box<str>> {
    /// 按 `&str` 查询，命中已有 key 时不产生堆分配。
    pub fn admit_str(&self, key: &str, now: Instant) -> Option<u64> {
        let mut states = self.states.lock().unwrap_or_else(PoisonError::into_inner);
        let state = match states.get_mut(key) {
            Some(state) => state,
            None => states.entry(key.into()).or_default(),
        };
        state.admit(self.interval, now)
    }
}

impl<K: Eq + Hash> Default for KeyedLogWindow<K> {
    fn default() -> Self {
        Self::default_window()
    }
}

/// 双原子 + 轮次锁的快速路径告警窗口：热路径压制无锁，窗口推进期同一窗口仅放行一条并带出合并计数。
pub struct WarnWindow {
    started: Instant,
    interval_ms: u64,
    next_ms: AtomicU64,
    suppressed: AtomicU64,
    turn: TurnLock,
}

impl WarnWindow {
    /// 以指定窗口时长构造告警窗口。
    pub fn new(interval: Duration) -> Self {
        let interval_ms = u64::try_from(interval.as_millis()).unwrap_or(u64::MAX);
        Self {
            started: Instant::now(),
            interval_ms,
            next_ms: AtomicU64::new(0),
            suppressed: AtomicU64::new(0),
            turn: TurnLock::new(()),
        }
    }

    /// 返回 `Some(suppressed)` 时调用方输出这一条日志。
    pub fn admit(&self) -> Option<u64> {
        self.admit_at_ms(self.started.elapsed().as_millis() as u64)
    }

    /// 以调用方提供的毫秒时刻判定是否放行（使用构造时的 `interval`）。
    pub fn admit_at_ms(&self, now_ms: u64) -> Option<u64> {
        self.record(now_ms, self.interval_ms)
    }

    /// 以调用方提供的单调时刻与窗口长度判定是否放行。
    pub fn record(&self, now: u64, interval: u64) -> Option<u64> {
        if now >= self.next_ms.load(Ordering::Acquire) {
            // 先取走计数再推进窗口：推进之后的失败只进入下一窗口的计数，不被本条日志吞掉。
            let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
            if now >= self.next_ms.load(Ordering::Acquire) {
                let merged = self.suppressed.swap(0, Ordering::AcqRel);
                self.next_ms
                    .store(now.saturating_add(interval), Ordering::Release);
                return Some(merged);
            }
        }
        self.suppressed.fetch_add(1, Ordering::AcqRel);
        None
    }

    /// 重置窗口状态，仅用于测试隔离进程级静态告警窗口。
    #[doc(hidden)]
    pub fn reset(&self) {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        self.suppressed.store(0, Ordering::Release);
        self.next_ms.store(0, Ordering::Release);
    }
}

impl Default for WarnWindow {
    fn default() -> Self {
        Self::new(DEFAULT_WARN_WINDOW)
    }
}

/// 无锁秒级单条告警限频器：同一窗口内通过 CAS 保证只有一个放行者。
pub struct SecThrottle {
    window_secs: u64,
    last: AtomicU64,
}

impl SecThrottle {
    /// 以秒级窗口构造限频器。
    pub fn new(window_secs: u64) -> Self {
        Self {
            window_secs,
            last: AtomicU64::new(0),
        }
    }

    /// 距上次放行满一个窗口才放行；先前读数被别的线程抢先改写时放弃本条。
    pub fn due(&self, now_secs: u64) -> bool {
        let last = self.last.load(Ordering::Relaxed);
        now_secs >= last.saturating_add(self.window_secs)
            && self
                .last
                .compare_exchange(last, now_secs, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
    }

    /// 使用当前 Unix 秒判定是否应放行。
    pub fn due_now(&self) -> bool {
        self.due(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_secs()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::ErrorKind;

    #[test]
    fn log_window_admits_once_per_interval_and_reports_suppressed() {
        let window = LogWindow::new(Duration::from_secs(10));
        let start = Instant::now();
        assert_eq!(window.admit(start), Some(0));
        for _ in 0..4 {
            assert_eq!(window.admit(start + Duration::from_secs(1)), None);
        }
        assert_eq!(window.admit(start + Duration::from_secs(10)), Some(4));
        assert_eq!(window.admit(start + Duration::from_secs(11)), None);
        assert_eq!(
            window.admit_forced(start + Duration::from_secs(12), true),
            Some(1)
        );
    }

    #[test]
    fn keyed_log_window_isolates_keys() {
        let gate = KeyedLogWindow::default_window();
        let start = Instant::now();
        assert_eq!(gate.admit(ErrorKind::StorageFull, start), Some(0));
        assert_eq!(gate.admit(ErrorKind::StorageFull, start), None);
        assert_eq!(
            gate.admit(ErrorKind::StorageFull, start + DEFAULT_LOG_WINDOW / 2),
            None
        );
        assert_eq!(gate.admit(ErrorKind::ReadOnlyFilesystem, start), Some(0));
        assert_eq!(
            gate.admit(ErrorKind::StorageFull, start + DEFAULT_LOG_WINDOW),
            Some(2)
        );
        assert_eq!(
            gate.admit(ErrorKind::StorageFull, start + DEFAULT_LOG_WINDOW),
            None
        );
    }

    #[test]
    fn keyed_str_window_reuses_keys() {
        let windows = KeyedLogWindow::<Box<str>>::new(Duration::from_secs(10));
        let start = Instant::now();
        assert_eq!(windows.admit_str("/a", start), Some(0));
        assert_eq!(windows.admit_str("/a", start), None);
        assert_eq!(windows.admit_str("/b", start), Some(0));
        assert_eq!(
            windows.admit_str("/a", start + Duration::from_secs(10)),
            Some(1)
        );
    }

    #[test]
    fn warn_window_merges_within_window() {
        let window = WarnWindow::default();
        assert_eq!(window.admit_at_ms(0), Some(0));
        for now in [1, 30_000, 59_999] {
            assert_eq!(window.admit_at_ms(now), None);
        }
        assert_eq!(window.admit_at_ms(60_000), Some(3));
        assert_eq!(window.admit_at_ms(60_001), None);
        assert_eq!(window.admit_at_ms(500_000), Some(1));
    }

    #[test]
    fn sec_throttle_admits_once_per_window() {
        let throttle = SecThrottle::new(10);
        assert!(throttle.due(10));
        assert!(!throttle.due(10));
        assert!(!throttle.due(19));
        assert!(throttle.due(20));
    }
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::{SecThrottle, WarnWindow};
    use loom::sync::atomic::Ordering;
    use loom::sync::Arc;
    use loom::thread;

    /// 同一秒里的并发调用只放行一条：拿到同一先前读数的线程不能都认为窗口已过。
    #[test]
    fn sec_throttle_only_one_caller_in_the_same_window_is_admitted() {
        loom::model(|| {
            let throttle = Arc::new(SecThrottle::new(10));
            let workers: Vec<_> = (0..2)
                .map(|_| {
                    let throttle = throttle.clone();
                    thread::spawn(move || throttle.due(10))
                })
                .collect();
            let admitted = workers
                .into_iter()
                .map(|worker| worker.join().unwrap())
                .filter(|admitted| *admitted)
                .count();
            assert_eq!(admitted, 1);
        });
    }

    /// 同一窗口的并发失败至多一条 warn，其余进入下一次的 suppressed，失败总数不丢。
    #[test]
    fn warn_window_one_warning_per_window_and_every_failure_is_counted() {
        loom::model(|| {
            let window = Arc::new(WarnWindow::default());
            let fail = || {
                let window = window.clone();
                thread::spawn(move || window.record(1_000, 30_000))
            };
            let first = fail();
            let second = fail();
            let first = first.join().unwrap();
            let second = second.join().unwrap();
            let mut warned = 0;
            let mut suppressed = 0;
            for outcome in [first, second] {
                if let Some(count) = outcome {
                    warned += 1;
                    suppressed += count;
                }
            }
            assert!(warned <= 1, "one window wrote {warned} warnings");
            let closing = window
                .record(1_000_000, 30_000)
                .expect("closing window warns");
            assert_eq!(warned + 1 + suppressed + closing, 3);
        });
    }

    /// 同一窗口内的并发拒绝只放行一条日志，放行的那条报出的合并数加上窗口残留计数等于拒绝总数。
    #[test]
    fn warn_window_concurrent_rejections_admit_one_warning_and_account_for_the_rest() {
        loom::model(|| {
            let window = Arc::new(WarnWindow::default());
            let workers: Vec<_> = (0..3)
                .map(|_| {
                    let window = Arc::clone(&window);
                    thread::spawn(move || window.admit_at_ms(5))
                })
                .collect();
            let admitted: Vec<Option<u64>> = workers
                .into_iter()
                .map(|worker| worker.join().unwrap())
                .collect();
            let merged: u64 = admitted.iter().flatten().sum();
            assert_eq!(admitted.iter().filter(|result| result.is_some()).count(), 1);
            assert_eq!(merged + window.suppressed.load(Ordering::Acquire), 2);
        });
    }
}
