use std::sync::atomic::{AtomicU64, Ordering};

static EXHAUSTED: AtomicU64 = AtomicU64::new(0);

pub(crate) fn count() -> u64 {
    EXHAUSTED.load(Ordering::Relaxed)
}

#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
pub(crate) fn record() {
    EXHAUSTED.fetch_add(1, Ordering::Relaxed);
    tracing::warn!(
        kind = "pool_exhausted",
        "auth store business pool gave no connection; the probe connection answered"
    );
}
