use crate::presence::sync::atomic::{AtomicU64, Ordering};

/// LWW 混合逻辑时钟的原子核心：高位跟随墙钟毫秒，低位在同毫秒内递增，并吸收已观测到的远端值。
/// `next` 的 CAS 循环让并发发放成链，返回值互不相同。
pub(crate) struct SequenceClock {
    seq: AtomicU64,
}

impl SequenceClock {
    pub(crate) fn new() -> Self {
        Self {
            seq: AtomicU64::new(0),
        }
    }

    pub(crate) fn next(&self, wall: u64) -> u64 {
        let mut current = self.seq.load(Ordering::Relaxed);
        loop {
            let next = current.saturating_add(1).max(wall);
            match self
                .seq
                .compare_exchange_weak(current, next, Ordering::AcqRel, Ordering::Relaxed)
            {
                Ok(_) => return next,
                Err(observed) => current = observed,
            }
        }
    }

    pub(crate) fn observe(&self, seq: u64) {
        self.seq.fetch_max(seq, Ordering::AcqRel);
    }

    pub(crate) fn current(&self) -> u64 {
        self.seq.load(Ordering::Acquire)
    }

    /// 分配一个对端可接纳的 seq。窗口按分配出的值判定，不能被之后的重编号改判：帧里的 seq 是拷贝，`install` 改不到已入队的帧。
    pub(crate) fn issue_admissible(&self, wall: u64, lead: u64) -> Option<u64> {
        let seq = self.next(wall);
        within_lead(seq, wall, lead).then_some(seq)
    }

    /// 墙钟失控后的重新编号；调用方持有 mutation 与 apply 锁。分配方与 `install` 共用这把锁，但锁只保证顺序，不保证可接纳：失控期间分配出的值照样越界，分配方要自己判定。
    pub(crate) fn install(&self, floor: u64) {
        self.seq.store(floor, Ordering::Release);
    }
}

/// 对端按 `sequence <= 本机墙钟 + lead` 接纳一帧。
pub(crate) fn within_lead(seq: u64, wall: u64, lead: u64) -> bool {
    seq <= wall.saturating_add(lead)
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::SequenceClock;
    use loom::sync::Arc;
    use loom::thread;

    const WALL: u64 = 5;
    const OBSERVED: u64 = 100;
    const LEAD: u64 = 100;
    const RUNAWAY: u64 = 1 << 40;

    /// 并发发放与观测：发放值互不相同、不小于墙钟，观测不会把已经走到更高处的时钟压回去。
    /// `observe` 用 store 代替 `fetch_max` 时，观测线程把时钟压回 100，后面两条断言随之失败。
    #[test]
    fn concurrent_issues_stay_distinct_and_above_observed_values() {
        loom::model(|| {
            let clock = Arc::new(SequenceClock::new());
            let high = clock.next(OBSERVED + 10);
            let issuer = |clock: Arc<SequenceClock>| {
                thread::spawn(move || [clock.next(WALL), clock.next(WALL)])
            };
            let first = issuer(clock.clone());
            let second = issuer(clock.clone());
            let observer = {
                let clock = clock.clone();
                thread::spawn(move || {
                    clock.observe(OBSERVED);
                    clock.next(WALL)
                })
            };
            let first = first.join().unwrap();
            let second = second.join().unwrap();
            let after_observe = observer.join().unwrap();
            let mut issued: Vec<u64> = first.into_iter().chain(second).collect();
            issued.push(after_observe);
            let mut sorted = issued.clone();
            sorted.sort_unstable();
            sorted
                .windows(2)
                .for_each(|pair| assert!(pair[0] < pair[1], "{issued:?}"));
            assert!(issued.iter().all(|value| *value >= WALL), "{issued:?}");
            assert!(
                after_observe > high,
                "{after_observe} 必须大于已发放的最高值 {high}"
            );
            assert!(clock.current() >= high, "观测不能把时钟压回 {high} 以下");
        });
    }

    /// 分配与重编号交错：分配方要按自己拿到的值判定窗口，不能读重编号之后的当前值。
    /// 实现改成「先 `next`、再用 `current()` 判定」时，重编号把当前值降回窗口内，失控期间分配的 seq 会被当成可接纳，用例失败。
    #[test]
    fn a_sequence_issued_under_a_runaway_clock_is_never_admitted() {
        loom::model(|| {
            let clock = Arc::new(SequenceClock::new());
            clock.next(RUNAWAY);
            let issuer = {
                let clock = clock.clone();
                thread::spawn(move || clock.issue_admissible(WALL, LEAD))
            };
            let rebaser = {
                let clock = clock.clone();
                thread::spawn(move || clock.install(WALL))
            };
            let issued = issuer.join().unwrap();
            rebaser.join().unwrap();
            if let Some(seq) = issued {
                assert!(seq <= WALL + LEAD, "发放 {seq} 超出 {WALL}+{LEAD} 的窗口");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::SequenceClock;

    /// 重新编号把时钟钉到新下界：之后发放的值一定大于下界，墙钟更小时也一样。
    /// `install` 若写成 store(0)，这里拿到的是墙钟 5。
    #[test]
    fn an_install_sets_a_floor_later_issues_must_clear() {
        let clock = SequenceClock::new();
        clock.next(1 << 40);
        clock.install(9);
        assert_eq!(clock.current(), 9);
        assert!(clock.next(5) > 9, "安装之后发放的 seq 必须大于下界");
    }
}
