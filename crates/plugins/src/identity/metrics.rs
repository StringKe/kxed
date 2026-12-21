//! 低基数 Prometheus 指标记录器：仅按 `realm` / `method` / `outcome` / `reason` 分桶，严禁高基数标签。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// 进程内低基数身份指标计数器（同时写入 `metrics` 门面与原子快照供测试和诊断读取）。
#[derive(Clone, Default)]
pub struct IdentityMetrics {
    inner: Arc<IdentityMetricsInner>,
}

#[derive(Default)]
struct IdentityMetricsInner {
    auth_ok: AtomicU64,
    auth_failed: AtomicU64,
    auth_rate_limited: AtomicU64,
    auth_outage: AtomicU64,
    sessions_issued: AtomicU64,
    sessions_revoked: AtomicU64,
    session_cache_hits: AtomicU64,
    session_cache_misses: AtomicU64,
    guests_created: AtomicU64,
    guests_upgraded: AtomicU64,
}

/// 指标快照（测试与 `/inspect` 面板用）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IdentityMetricsSnapshot {
    pub auth_ok: u64,
    pub auth_failed: u64,
    pub auth_rate_limited: u64,
    pub auth_outage: u64,
    pub sessions_issued: u64,
    pub sessions_revoked: u64,
    pub session_cache_hits: u64,
    pub session_cache_misses: u64,
    pub guests_created: u64,
    pub guests_upgraded: u64,
}

impl IdentityMetrics {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record_auth(
        &self,
        realm: &str,
        method: &'static str,
        outcome: &'static str,
        reason: &'static str,
    ) {
        match outcome {
            "ok" => {
                self.inner.auth_ok.fetch_add(1, Ordering::Relaxed);
            }
            "rate_limited" => {
                self.inner.auth_rate_limited.fetch_add(1, Ordering::Relaxed);
            }
            "unavailable" => {
                self.inner.auth_outage.fetch_add(1, Ordering::Relaxed);
            }
            _ => {
                self.inner.auth_failed.fetch_add(1, Ordering::Relaxed);
            }
        }
        #[cfg(feature = "seaorm")]
        metrics::counter!(
            "kxed_identity_auth_total",
            "realm" => sanitize_realm_label(realm),
            "method" => method,
            "outcome" => outcome,
            "reason" => reason,
        )
        .increment(1);
        let _ = (realm, method, reason);
    }

    pub fn record_session_issued(&self, realm: &str, kind: &'static str) {
        self.inner.sessions_issued.fetch_add(1, Ordering::Relaxed);
        #[cfg(feature = "seaorm")]
        metrics::counter!(
            "kxed_identity_sessions_issued_total",
            "realm" => sanitize_realm_label(realm),
            "kind" => kind,
        )
        .increment(1);
        let _ = (realm, kind);
    }

    pub fn record_session_revoked(&self, realm: &str, reason: &'static str, count: u64) {
        self.inner
            .sessions_revoked
            .fetch_add(count, Ordering::Relaxed);
        #[cfg(feature = "seaorm")]
        metrics::counter!(
            "kxed_identity_sessions_revoked_total",
            "realm" => sanitize_realm_label(realm),
            "reason" => reason,
        )
        .increment(count);
        let _ = (realm, reason);
    }

    pub fn record_session_cache(&self, hit: bool) {
        if hit {
            self.inner
                .session_cache_hits
                .fetch_add(1, Ordering::Relaxed);
        } else {
            self.inner
                .session_cache_misses
                .fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn record_guest_created(&self, realm: &str) {
        self.inner.guests_created.fetch_add(1, Ordering::Relaxed);
        let _ = realm;
    }

    pub fn record_guest_upgraded(&self, realm: &str) {
        self.inner.guests_upgraded.fetch_add(1, Ordering::Relaxed);
        let _ = realm;
    }

    pub fn snapshot(&self) -> IdentityMetricsSnapshot {
        IdentityMetricsSnapshot {
            auth_ok: self.inner.auth_ok.load(Ordering::Relaxed),
            auth_failed: self.inner.auth_failed.load(Ordering::Relaxed),
            auth_rate_limited: self.inner.auth_rate_limited.load(Ordering::Relaxed),
            auth_outage: self.inner.auth_outage.load(Ordering::Relaxed),
            sessions_issued: self.inner.sessions_issued.load(Ordering::Relaxed),
            sessions_revoked: self.inner.sessions_revoked.load(Ordering::Relaxed),
            session_cache_hits: self.inner.session_cache_hits.load(Ordering::Relaxed),
            session_cache_misses: self.inner.session_cache_misses.load(Ordering::Relaxed),
            guests_created: self.inner.guests_created.load(Ordering::Relaxed),
            guests_upgraded: self.inner.guests_upgraded.load(Ordering::Relaxed),
        }
    }
}

#[cfg(feature = "seaorm")]
fn sanitize_realm_label(realm: &str) -> String {
    if realm.len() <= 32
        && realm
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        realm.to_owned()
    } else {
        "other".to_owned()
    }
}
