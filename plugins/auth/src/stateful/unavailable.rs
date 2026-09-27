use super::AuthError;
use std::cell::RefCell;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// `AuthError::Unavailable` 的原因类别。对外 503 不带原因，运维只能靠这里的类别定位故障。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum UnavailableCause {
    StoreQuery,
    StoreTimeout,
    StorePoisoned,
    StoreCorrupt,
    ForeignGuard,
    ValidatorTimeout,
    ValidatorMissing,
    ValidatorFailed,
    CookieStore,
    CookieUnbound,
    SessionLayerMissing,
    RequestContextMissing,
    Clock,
    Entropy,
}

const CAUSES: usize = 14;
const LOG_WINDOW: Duration = Duration::from_secs(10);

static COUNTS: [AtomicU64; CAUSES] = [const { AtomicU64::new(0) }; CAUSES];

thread_local! {
    static WINDOWS: RefCell<[Window; CAUSES]> = const {
        RefCell::new([Window { logged_at: None, suppressed: 0 }; CAUSES])
    };
}

#[derive(Clone, Copy)]
struct Window {
    logged_at: Option<Instant>,
    suppressed: u64,
}

impl UnavailableCause {
    pub const ALL: [Self; CAUSES] = [
        Self::StoreQuery,
        Self::StoreTimeout,
        Self::StorePoisoned,
        Self::StoreCorrupt,
        Self::ForeignGuard,
        Self::ValidatorTimeout,
        Self::ValidatorMissing,
        Self::ValidatorFailed,
        Self::CookieStore,
        Self::CookieUnbound,
        Self::SessionLayerMissing,
        Self::RequestContextMissing,
        Self::Clock,
        Self::Entropy,
    ];

    /// 进程内该类别产生 `Unavailable` 的累计次数，不受日志限流影响。
    pub fn count(self) -> u64 {
        COUNTS[self as usize].load(Ordering::Relaxed)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::StoreQuery => "store_query",
            Self::StoreTimeout => "store_timeout",
            Self::StorePoisoned => "store_poisoned",
            Self::StoreCorrupt => "store_corrupt",
            Self::ForeignGuard => "foreign_guard",
            Self::ValidatorTimeout => "validator_timeout",
            Self::ValidatorMissing => "validator_missing",
            Self::ValidatorFailed => "validator_failed",
            Self::CookieStore => "cookie_store",
            Self::CookieUnbound => "cookie_unbound",
            Self::SessionLayerMissing => "session_layer_missing",
            Self::RequestContextMissing => "request_context_missing",
            Self::Clock => "clock",
            Self::Entropy => "entropy",
        }
    }
}

impl fmt::Display for UnavailableCause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl AuthError {
    /// 产生 `Unavailable` 的唯一入口：折叠成 503 的同时按类别计数并写限流后的 warn。
    pub fn unavailable(cause: UnavailableCause) -> Self {
        report(cause, None);
        Self::Unavailable
    }

    /// `detail` 进入日志，调用方只传错误文本或 guard 名，不传记录内容与凭据。
    pub fn unavailable_by(cause: UnavailableCause, detail: impl fmt::Display) -> Self {
        report(cause, Some(&detail));
        Self::Unavailable
    }
}

fn report(cause: UnavailableCause, detail: Option<&dyn fmt::Display>) {
    COUNTS[cause as usize].fetch_add(1, Ordering::Relaxed);
    if let Some(suppressed) = admit(cause) {
        tracing::warn!(
            cause = cause.as_str(),
            detail = detail.map(tracing::field::display),
            suppressed,
            "authentication unavailable"
        );
    }
}

/// 存储故障期间每个请求都失败，按线程与类别限流后日志量上界是线程数乘类别数，与请求量无关；
/// 线程本地窗口不需要跨线程加锁，窗口内省略的次数随下一条日志写出。
fn admit(cause: UnavailableCause) -> Option<u64> {
    WINDOWS.with(|windows| {
        let window = &mut windows.borrow_mut()[cause as usize];
        let now = Instant::now();
        if window
            .logged_at
            .is_some_and(|logged_at| now.duration_since(logged_at) < LOG_WINDOW)
        {
            window.suppressed += 1;
            return None;
        }
        window.logged_at = Some(now);
        Some(std::mem::take(&mut window.suppressed))
    })
}
