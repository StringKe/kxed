//! 登录与两步验证配额饱和计数：每次触顶累加指标，告警日志按进程每 60 秒限频至多一条并携带 `suppressed` 省略计数。

use super::announce::Announce;
use crate::auth::sync::atomic::{AtomicU64, Ordering};
#[cfg(not(all(kxed_loom, test)))]
use std::sync::OnceLock;
#[cfg(not(all(kxed_loom, test)))]
use std::time::Instant;

const WINDOW_SECS: u64 = 60;

pub(crate) struct Saturation {
    hits: AtomicU64,
    #[cfg(not(all(kxed_loom, test)))]
    anchor: OnceLock<Instant>,
    announce: Announce,
}

#[cfg(not(all(kxed_loom, test)))]
pub(crate) static ACCOUNT: Saturation = Saturation::new();

#[cfg(not(all(kxed_loom, test)))]
pub(crate) static TWO_FACTOR: Saturation = Saturation::new();

impl Saturation {
    #[cfg(not(all(kxed_loom, test)))]
    pub(crate) const fn new() -> Self {
        Self {
            hits: AtomicU64::new(0),
            anchor: OnceLock::new(),
            announce: Announce::new(),
        }
    }

    #[cfg(all(kxed_loom, test))]
    pub(crate) fn new() -> Self {
        Self {
            hits: AtomicU64::new(0),
            announce: Announce::new(),
        }
    }

    /// 累加一次饱和计数；返回 `Some(suppressed)` 时由调用方输出本窗口唯一一条告警。
    #[cfg(not(all(kxed_loom, test)))]
    pub(crate) fn hit(&self) -> Option<u64> {
        let now = self.anchor.get_or_init(Instant::now).elapsed().as_secs();
        self.hit_at(now)
    }

    pub(crate) fn hit_at(&self, now: u64) -> Option<u64> {
        self.hits.fetch_add(1, Ordering::Relaxed);
        self.announce.enter(now, WINDOW_SECS)
    }

    pub(crate) fn count(&self) -> u64 {
        self.hits.load(Ordering::Relaxed)
    }
}

#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
#[cfg(not(all(kxed_loom, test)))]
pub(crate) fn account_hit() -> Option<u64> {
    ACCOUNT.hit()
}

#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
#[cfg(all(kxed_loom, test))]
pub(crate) fn account_hit() -> Option<u64> {
    None
}

#[cfg(not(all(kxed_loom, test)))]
pub(crate) fn two_factor_hit() -> Option<u64> {
    TWO_FACTOR.hit()
}

#[cfg(all(kxed_loom, test))]
pub(crate) fn two_factor_hit() -> Option<u64> {
    None
}

pub(crate) fn account_count() -> u64 {
    #[cfg(not(all(kxed_loom, test)))]
    {
        ACCOUNT.count()
    }
    #[cfg(all(kxed_loom, test))]
    {
        0
    }
}

pub(crate) fn two_factor_count() -> u64 {
    #[cfg(not(all(kxed_loom, test)))]
    {
        TWO_FACTOR.count()
    }
    #[cfg(all(kxed_loom, test))]
    {
        0
    }
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::Saturation;
    use loom::sync::Arc;
    use loom::thread;

    /// 同一窗口内的并发饱和仅输出一条告警，其余计入 `suppressed`，总计数不丢失。
    #[test]
    fn concurrent_saturation_hits_log_once_and_count_every_hit() {
        loom::model(|| {
            let saturation = Arc::new(Saturation::new());
            let callers: Vec<_> = (0..2)
                .map(|_| {
                    let saturation = saturation.clone();
                    thread::spawn(move || saturation.hit_at(60))
                })
                .collect();
            let outcomes: Vec<_> = callers
                .into_iter()
                .map(|caller| caller.join().unwrap())
                .collect();
            let logged: Vec<u64> = outcomes.iter().flatten().copied().collect();
            assert_eq!(logged.len(), 1, "同一窗口只有一条 warn：{outcomes:?}");
            assert_eq!(saturation.count(), 2);
        });
    }
}
