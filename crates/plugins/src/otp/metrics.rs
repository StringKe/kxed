use std::sync::atomic::{AtomicU64, Ordering};

const ISSUE_TOTAL: &str = "kxed_otp_issue_total";
const VERIFY_TOTAL: &str = "kxed_otp_verify_total";
const REVOKE_TOTAL: &str = "kxed_otp_revoke_total";

/// OTP 服务的进程内原子计数与 Prometheus 指标记录器。
#[derive(Debug, Default)]
pub struct OtpMetrics {
    issue_ok: AtomicU64,
    issue_cooldown: AtomicU64,
    verify_ok: AtomicU64,
    verify_failure: AtomicU64,
    verify_lock: AtomicU64,
    revoke_ok: AtomicU64,
}

impl OtpMetrics {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn record_issue_ok(&self) {
        self.issue_ok.fetch_add(1, Ordering::Relaxed);
        metrics::counter!(ISSUE_TOTAL, "outcome" => "ok").increment(1);
    }

    pub(crate) fn record_issue_cooldown(&self) {
        self.issue_cooldown.fetch_add(1, Ordering::Relaxed);
        metrics::counter!(ISSUE_TOTAL, "outcome" => "cooldown").increment(1);
    }

    pub(crate) fn record_issue_error(&self, outcome: &'static str) {
        metrics::counter!(ISSUE_TOTAL, "outcome" => outcome).increment(1);
    }

    pub(crate) fn record_verify_ok(&self) {
        self.verify_ok.fetch_add(1, Ordering::Relaxed);
        metrics::counter!(VERIFY_TOTAL, "outcome" => "ok").increment(1);
    }

    pub(crate) fn record_verify_invalid_code(&self) {
        self.verify_failure.fetch_add(1, Ordering::Relaxed);
        metrics::counter!(VERIFY_TOTAL, "outcome" => "invalid_code").increment(1);
    }

    pub(crate) fn record_verify_lock(&self) {
        self.verify_failure.fetch_add(1, Ordering::Relaxed);
        self.verify_lock.fetch_add(1, Ordering::Relaxed);
        metrics::counter!(VERIFY_TOTAL, "outcome" => "locked").increment(1);
    }

    pub(crate) fn record_verify_miss(&self, outcome: &'static str) {
        self.verify_failure.fetch_add(1, Ordering::Relaxed);
        metrics::counter!(VERIFY_TOTAL, "outcome" => outcome).increment(1);
    }

    pub(crate) fn record_verify_error(&self) {
        metrics::counter!(VERIFY_TOTAL, "outcome" => "error").increment(1);
    }

    pub(crate) fn record_revoke(&self, outcome: &'static str) {
        if outcome == "ok" {
            self.revoke_ok.fetch_add(1, Ordering::Relaxed);
        }
        metrics::counter!(REVOKE_TOTAL, "outcome" => outcome).increment(1);
    }

    /// 累计成功签发次数。
    pub fn issue_total(&self) -> u64 {
        self.issue_ok.load(Ordering::Relaxed)
    }

    /// 累计因冷却期被拦截的签发次数。
    pub fn issue_cooldown_total(&self) -> u64 {
        self.issue_cooldown.load(Ordering::Relaxed)
    }

    /// 累计校验成功并消费的次数。
    pub fn verify_total(&self) -> u64 {
        self.verify_ok.load(Ordering::Relaxed)
    }

    /// 累计校验未通过次数（含验证码错误、已锁定、已过期、不存在）。
    pub fn verify_failure_total(&self) -> u64 {
        self.verify_failure.load(Ordering::Relaxed)
    }

    /// 累计因达到尝试上限触发锁定作废的次数。
    pub fn verify_lock_total(&self) -> u64 {
        self.verify_lock.load(Ordering::Relaxed)
    }

    /// 累计主动吊销成功次数。
    pub fn revoke_total(&self) -> u64 {
        self.revoke_ok.load(Ordering::Relaxed)
    }
}
