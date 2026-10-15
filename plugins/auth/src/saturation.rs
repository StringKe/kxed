//! 额度满额的信号：每次满额计数，warn 每进程每 60 秒至多一条，`suppressed` 是其间省略的条数，日志量不随攻击来源数增长。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Instant;

pub(crate) struct Saturation {
    hits: AtomicU64,
    anchor: OnceLock<Instant>,
    next_log: AtomicU64,
    suppressed: AtomicU64,
    turn: Mutex<()>,
}

/// `with_accounts()` 账户表登录的账户维度额度 `ACCOUNT_LOGIN_QUOTA`。
pub(crate) static ACCOUNT: Saturation = Saturation::new();

/// 两步登录第二步与 TOTP 确认共用的 `SECOND_FACTOR_QUOTA`。
pub(crate) static SECOND_FACTOR: Saturation = Saturation::new();

impl Saturation {
    const fn new() -> Self {
        Self {
            hits: AtomicU64::new(0),
            anchor: OnceLock::new(),
            next_log: AtomicU64::new(0),
            suppressed: AtomicU64::new(0),
            turn: Mutex::new(()),
        }
    }

    /// 计一次满额；返回 `Some(suppressed)` 时由调用方写这一条 warn。
    pub(crate) fn hit(&self) -> Option<u64> {
        self.hits.fetch_add(1, Ordering::Relaxed);
        let now = self.anchor.get_or_init(Instant::now).elapsed().as_secs();
        let due = || now >= self.next_log.load(Ordering::Acquire);
        if due() {
            let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
            if due() {
                self.next_log.store(now + 60, Ordering::Release);
                return Some(self.suppressed.swap(0, Ordering::AcqRel));
            }
        }
        self.suppressed.fetch_add(1, Ordering::AcqRel);
        None
    }

    pub(crate) fn count(&self) -> u64 {
        self.hits.load(Ordering::Relaxed)
    }
}
