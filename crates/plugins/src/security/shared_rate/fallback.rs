//! Redis 共享 HTTP 限流故障降级与熔断状态机：连续失败后短路跳过 Redis、单飞定时试探恢复，并在降级期按同额度回退本进程限流。

use crate::security::guards::warn_rate::WarnRate;
use crate::security::rate::ClientKey;
use crate::security::route_rate::keyed_counter::{CounterReject, KeyedCounter, MAX_KEYS};
use crate::security::{RateLimitConfig, RateLimitFailurePolicy};
use governor::Quota;
use kxed_core::http::Request;
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// 连续多少次 Redis 失败/超时后打开降级短路窗口。
pub(crate) const DEFAULT_FAILURE_THRESHOLD: u32 = 3;
/// 降级期间单飞试探 Redis 恢复的间隔。
pub(crate) const DEFAULT_PROBE_INTERVAL: Duration = Duration::from_secs(5);
/// 降级/恢复告警抑制窗口（秒）。
const WARN_WINDOW_SECS: u64 = 60;

pub(crate) enum BackendAttempt<'a> {
    Normal,
    Probe(#[allow(dead_code)] ProbeGuard<'a>),
    SkipDegraded,
}

pub(crate) struct ProbeGuard<'a> {
    in_flight: &'a AtomicBool,
}

impl Drop for ProbeGuard<'_> {
    fn drop(&mut self) {
        self.in_flight.store(false, Ordering::Release);
    }
}

pub(crate) struct BackendCircuit {
    origin: Instant,
    failure_threshold: u32,
    probe_interval_ms: u64,
    consecutive_failures: AtomicU32,
    degraded: AtomicBool,
    next_probe_ms: AtomicU64,
    probe_in_flight: AtomicBool,
    warn_fallback: WarnRate,
    warn_recover: WarnRate,
}

impl BackendCircuit {
    pub(crate) fn new(failure_threshold: u32, probe_interval: Duration) -> Self {
        Self {
            origin: Instant::now(),
            failure_threshold: failure_threshold.max(1),
            probe_interval_ms: u64::try_from(probe_interval.as_millis())
                .unwrap_or(u64::MAX)
                .max(1),
            consecutive_failures: AtomicU32::new(0),
            degraded: AtomicBool::new(false),
            next_probe_ms: AtomicU64::new(0),
            probe_in_flight: AtomicBool::new(false),
            warn_fallback: WarnRate::new(),
            warn_recover: WarnRate::new(),
        }
    }

    fn elapsed_ms(&self) -> u64 {
        u64::try_from(self.origin.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn elapsed_secs(&self) -> u64 {
        self.origin.elapsed().as_secs().saturating_add(1)
    }

    pub(crate) fn begin_attempt(&self) -> BackendAttempt<'_> {
        if !self.degraded.load(Ordering::Acquire) {
            return BackendAttempt::Normal;
        }
        let now_ms = self.elapsed_ms();
        let due_ms = self.next_probe_ms.load(Ordering::Acquire);
        if now_ms < due_ms {
            return BackendAttempt::SkipDegraded;
        }
        if self
            .probe_in_flight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return BackendAttempt::SkipDegraded;
        }
        // 先推进下一次试探时刻，避免并发请求在同一毫秒内重复抢试探。
        self.next_probe_ms.store(
            now_ms.saturating_add(self.probe_interval_ms),
            Ordering::Release,
        );
        BackendAttempt::Probe(ProbeGuard {
            in_flight: &self.probe_in_flight,
        })
    }

    pub(crate) fn record_success(&self) {
        self.consecutive_failures.store(0, Ordering::Release);
        if self.degraded.swap(false, Ordering::AcqRel)
            && self
                .warn_recover
                .admit(self.elapsed_secs(), WARN_WINDOW_SECS)
        {
            tracing::warn!(
                target: "kxed::security",
                event = "rate_limit_backend_recovered",
                reason = "redis_recovered",
                "shared Redis rate limit backend recovered; resuming shared counting"
            );
        }
    }

    pub(crate) fn record_failure(&self, reason: &'static str, policy: RateLimitFailurePolicy) {
        let fails = self
            .consecutive_failures
            .fetch_add(1, Ordering::AcqRel)
            .saturating_add(1);
        let now_ms = self.elapsed_ms();
        let opened = fails >= self.failure_threshold;
        if opened {
            self.degraded.store(true, Ordering::Release);
            self.next_probe_ms.store(
                now_ms.saturating_add(self.probe_interval_ms),
                Ordering::Release,
            );
        }
        if self
            .warn_fallback
            .admit(self.elapsed_secs(), WARN_WINDOW_SECS)
        {
            tracing::warn!(
                target: "kxed::security",
                event = "rate_limit_backend_fallback",
                reason,
                policy = ?policy,
                consecutive_failures = fails,
                circuit_open = opened,
                "shared Redis rate limit backend unavailable; applying failure policy"
            );
        }
    }

    #[cfg(test)]
    pub(crate) fn is_degraded(&self) -> bool {
        self.degraded.load(Ordering::Acquire)
    }
}

struct LocalCounterPair {
    counter: KeyedCounter,
    overflow: KeyedCounter,
}

impl LocalCounterPair {
    fn new(emission: Duration, burst: u32) -> Self {
        let burst = NonZeroU32::new(burst.max(1)).expect("non-zero burst");
        let quota = Quota::with_period(emission.max(Duration::from_nanos(1)))
            .expect("non-zero emission")
            .allow_burst(burst);
        Self {
            counter: KeyedCounter::new(quota, MAX_KEYS),
            overflow: KeyedCounter::new(quota, MAX_KEYS),
        }
    }

    fn check(&self, key: &ClientKey, request: &Request) -> Result<(), CounterReject> {
        let exact = match key.exact(request) {
            Ok(exact) => exact,
            Err(_) => return Err(CounterReject::Full),
        };
        match self.counter.check(exact) {
            Err(CounterReject::Full) => match key.network(request) {
                Ok(Some(network)) => self.overflow.check(network),
                _ => Err(CounterReject::Full),
            },
            verdict => verdict,
        }
    }
}

/// 与 Redis 全局档及各路径前缀分档同额度的本进程降级限流器。
pub(crate) struct LocalFallback {
    global: LocalCounterPair,
    routes: Vec<LocalCounterPair>,
}

impl LocalFallback {
    pub(crate) fn new(config: &RateLimitConfig) -> Self {
        let global = LocalCounterPair::new(config.emission(), config.burst);
        let routes = config
            .routes
            .iter()
            .map(|route| LocalCounterPair::new(route.emission(), route.burst))
            .collect();
        Self { global, routes }
    }

    pub(crate) fn check(
        &self,
        key: &ClientKey,
        request: &Request,
        matched_route_idx: Option<usize>,
    ) -> Result<(), CounterReject> {
        self.global.check(key, request)?;
        if let Some(route) = matched_route_idx.and_then(|idx| self.routes.get(idx)) {
            route.check(key, request)?;
        }
        Ok(())
    }
}
