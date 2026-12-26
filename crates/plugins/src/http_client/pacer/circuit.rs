//! 目标级出站熔断器（Closed / Open / HalfOpen），保守默认阈值：连续 5 次失败熔断 30 秒，半开最多 1 个探测请求、连续 2 次成功关闭。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 目标级熔断器配置（默认值保守）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct CircuitBreakerConfig {
    /// 连续失败达到该阈值后进入 `Open` 熔断态（默认 5）。
    pub failure_threshold: u32,
    /// `Open` 态持续时长（默认 30 秒）。
    pub open_duration: Duration,
    /// `HalfOpen` 态同时放行的最大探测请求数（默认 1）。
    pub half_open_max_probes: u32,
    /// `HalfOpen` 态连续成功达到该次数后恢复 `Closed`（默认 2）。
    pub success_threshold: u32,
}

impl Default for CircuitBreakerConfig {
    fn default() -> Self {
        Self {
            failure_threshold: 5,
            open_duration: Duration::from_secs(30),
            half_open_max_probes: 1,
            success_threshold: 2,
        }
    }
}

impl CircuitBreakerConfig {
    #[must_use]
    pub fn with_failure_threshold(mut self, failure_threshold: u32) -> Self {
        self.failure_threshold = failure_threshold;
        self
    }

    #[must_use]
    pub fn with_open_duration(mut self, open_duration: Duration) -> Self {
        self.open_duration = open_duration;
        self
    }

    #[must_use]
    pub fn with_half_open_max_probes(mut self, half_open_max_probes: u32) -> Self {
        self.half_open_max_probes = half_open_max_probes;
        self
    }

    #[must_use]
    pub fn with_success_threshold(mut self, success_threshold: u32) -> Self {
        self.success_threshold = success_threshold;
        self
    }
}

/// 当前熔断状态快照。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CircuitState {
    Closed,
    Open { retry_after: Duration },
    HalfOpen,
}

#[derive(Debug)]
enum EntryState {
    Closed {
        consecutive_failures: u32,
    },
    Open {
        opened_until: Instant,
    },
    HalfOpen {
        epoch: u64,
        in_flight: u32,
        consecutive_successes: u32,
    },
}

#[derive(Clone, Copy, Debug)]
enum PermitScope {
    Closed,
    HalfOpen(u64),
    Direct,
}

/// 放行令牌：将半开探测名额回收与上游健康上报解耦；任何路径丢弃时自动归还一次名额，不锁死后续请求。
pub struct CircuitPermit {
    breaker: Arc<Mutex<HashMap<String, EntryState>>>,
    config: CircuitBreakerConfig,
    target: String,
    scope: PermitScope,
    settled: bool,
}

impl CircuitPermit {
    /// 仅归还半开探测名额，不计入上游成功或失败（如响应超限 `TooLarge`、本地拒绝或取消）。
    pub fn release(mut self) {
        self.release_slot();
    }

    /// 归还探测名额并上报一次上游成功。
    pub fn record_success(mut self) {
        if self.settled {
            return;
        }
        self.settled = true;
        let mut guard = self.breaker.lock().unwrap_or_else(|e| e.into_inner());
        apply_success(&mut guard, &self.target, self.config, self.scope);
    }

    /// 结算本次探测并上报一次上游失败。
    pub fn record_failure(self) {
        self.record_failure_at(Instant::now());
    }

    /// 按显式时刻结算本次探测并上报一次上游失败，便于可控时钟测试。
    pub fn record_failure_at(mut self, now: Instant) {
        if self.settled {
            return;
        }
        self.settled = true;
        let mut guard = self.breaker.lock().unwrap_or_else(|e| e.into_inner());
        apply_failure(&mut guard, &self.target, self.config, now);
    }

    fn release_slot(&mut self) {
        if self.settled {
            return;
        }
        self.settled = true;
        if let PermitScope::HalfOpen(epoch) = self.scope {
            let mut guard = self.breaker.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(EntryState::HalfOpen {
                epoch: current,
                in_flight,
                ..
            }) = guard.get_mut(&self.target)
                && *current == epoch
            {
                *in_flight = in_flight.saturating_sub(1);
            }
        }
    }
}

impl Drop for CircuitPermit {
    fn drop(&mut self) {
        self.release_slot();
    }
}

/// 按目标键隔离的出站熔断器。
#[derive(Clone, Debug)]
pub struct TargetCircuitBreaker {
    config: CircuitBreakerConfig,
    entries: Arc<Mutex<HashMap<String, EntryState>>>,
    next_epoch: Arc<AtomicU64>,
}

impl Default for TargetCircuitBreaker {
    fn default() -> Self {
        Self::new(CircuitBreakerConfig::default())
    }
}

impl TargetCircuitBreaker {
    pub fn new(config: CircuitBreakerConfig) -> Self {
        Self {
            config: CircuitBreakerConfig {
                failure_threshold: config.failure_threshold.max(1),
                open_duration: config.open_duration.max(Duration::from_millis(100)),
                half_open_max_probes: config.half_open_max_probes.max(1),
                success_threshold: config.success_threshold.max(1),
            },
            entries: Arc::new(Mutex::new(HashMap::new())),
            next_epoch: Arc::new(AtomicU64::new(1)),
        }
    }

    /// 检查目标是否允许发出请求；处于熔断态或半开探测名额已满时返回建议等待时长。
    pub fn check(&self, target: &str) -> Result<CircuitPermit, Duration> {
        self.check_at(target, Instant::now())
    }

    fn permit(&self, target: &str, scope: PermitScope) -> CircuitPermit {
        CircuitPermit {
            breaker: Arc::clone(&self.entries),
            config: self.config,
            target: target.to_owned(),
            scope,
            settled: false,
        }
    }

    pub fn check_at(&self, target: &str, now: Instant) -> Result<CircuitPermit, Duration> {
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let entry = guard
            .entry(target.to_owned())
            .or_insert(EntryState::Closed {
                consecutive_failures: 0,
            });
        match entry {
            EntryState::Closed { .. } => Ok(self.permit(target, PermitScope::Closed)),
            EntryState::Open { opened_until } => {
                if now < *opened_until {
                    Err(opened_until.duration_since(now))
                } else {
                    let epoch = self.next_epoch.fetch_add(1, Ordering::Relaxed);
                    *entry = EntryState::HalfOpen {
                        epoch,
                        in_flight: 1,
                        consecutive_successes: 0,
                    };
                    Ok(self.permit(target, PermitScope::HalfOpen(epoch)))
                }
            }
            EntryState::HalfOpen {
                epoch, in_flight, ..
            } => {
                if *in_flight < self.config.half_open_max_probes {
                    *in_flight += 1;
                    Ok(self.permit(target, PermitScope::HalfOpen(*epoch)))
                } else {
                    Err(Duration::from_millis(200))
                }
            }
        }
    }

    /// 上报一次出站成功，清零失败计数或推进半开恢复。
    pub fn record_success(&self, target: &str) {
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        apply_success(&mut guard, target, self.config, PermitScope::Direct);
    }

    /// 上报一次出站失败，达到阈值或半开探测失败时立即打开熔断器。
    pub fn record_failure(&self, target: &str) {
        self.record_failure_at(target, Instant::now());
    }

    pub fn record_failure_at(&self, target: &str, now: Instant) {
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        apply_failure(&mut guard, target, self.config, now);
    }

    /// 查询当前熔断状态。
    pub fn state(&self, target: &str) -> CircuitState {
        self.state_at(target, Instant::now())
    }

    pub fn state_at(&self, target: &str, now: Instant) -> CircuitState {
        let guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        match guard.get(target) {
            None | Some(EntryState::Closed { .. }) => CircuitState::Closed,
            Some(EntryState::Open { opened_until }) => {
                if now < *opened_until {
                    CircuitState::Open {
                        retry_after: opened_until.duration_since(now),
                    }
                } else {
                    CircuitState::HalfOpen
                }
            }
            Some(EntryState::HalfOpen { .. }) => CircuitState::HalfOpen,
        }
    }
}

fn apply_success(
    entries: &mut HashMap<String, EntryState>,
    target: &str,
    config: CircuitBreakerConfig,
    scope: PermitScope,
) {
    match entries.get_mut(target) {
        Some(EntryState::Closed {
            consecutive_failures,
        }) => {
            *consecutive_failures = 0;
        }
        Some(entry @ EntryState::HalfOpen { .. }) => {
            let matches_epoch = match (scope, &*entry) {
                (PermitScope::Closed, _) => false,
                (PermitScope::Direct, _) => true,
                (PermitScope::HalfOpen(expected), EntryState::HalfOpen { epoch, .. }) => {
                    *epoch == expected
                }
                _ => false,
            };
            if !matches_epoch {
                return;
            }
            if let EntryState::HalfOpen {
                in_flight,
                consecutive_successes,
                ..
            } = entry
            {
                *in_flight = in_flight.saturating_sub(1);
                *consecutive_successes += 1;
                if *consecutive_successes >= config.success_threshold {
                    *entry = EntryState::Closed {
                        consecutive_failures: 0,
                    };
                }
            }
        }
        _ => {}
    }
}

fn apply_failure(
    entries: &mut HashMap<String, EntryState>,
    target: &str,
    config: CircuitBreakerConfig,
    now: Instant,
) {
    let entry = entries
        .entry(target.to_owned())
        .or_insert(EntryState::Closed {
            consecutive_failures: 0,
        });
    match entry {
        EntryState::Closed {
            consecutive_failures,
        } => {
            *consecutive_failures += 1;
            if *consecutive_failures >= config.failure_threshold {
                *entry = EntryState::Open {
                    opened_until: now + config.open_duration,
                };
            }
        }
        EntryState::HalfOpen { .. } | EntryState::Open { .. } => {
            *entry = EntryState::Open {
                opened_until: now + config.open_duration,
            };
        }
    }
}
