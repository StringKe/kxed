//! 目标级出站熔断器（Closed / Open / HalfOpen），保守默认阈值：连续 5 次失败熔断 30 秒，半开最多 1 个探测请求、连续 2 次成功关闭。

use std::collections::HashMap;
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
        in_flight: u32,
        consecutive_successes: u32,
    },
}

/// 放行令牌：若调用方未显式上报结果即丢弃，半开探测计数会自动归还，避免泄漏卡死。
pub struct CircuitPermit {
    breaker: Arc<Mutex<HashMap<String, EntryState>>>,
    target: String,
    half_open_probe: bool,
    settled: bool,
}

impl CircuitPermit {
    pub(crate) fn settle(mut self) {
        self.settled = true;
    }
}

impl Drop for CircuitPermit {
    fn drop(&mut self) {
        if self.half_open_probe && !self.settled {
            let mut guard = self.breaker.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(EntryState::HalfOpen { in_flight, .. }) = guard.get_mut(&self.target) {
                *in_flight = in_flight.saturating_sub(1);
            }
        }
    }
}

/// 按目标键隔离的出站熔断器。
#[derive(Clone, Debug)]
pub struct TargetCircuitBreaker {
    config: CircuitBreakerConfig,
    entries: Arc<Mutex<HashMap<String, EntryState>>>,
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
        }
    }

    /// 检查目标是否允许发出请求；处于熔断态或半开探测名额已满时返回建议等待时长。
    pub fn check(&self, target: &str) -> Result<CircuitPermit, Duration> {
        self.check_at(target, Instant::now())
    }

    pub fn check_at(&self, target: &str, now: Instant) -> Result<CircuitPermit, Duration> {
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let entry = guard
            .entry(target.to_owned())
            .or_insert(EntryState::Closed {
                consecutive_failures: 0,
            });
        match entry {
            EntryState::Closed { .. } => Ok(CircuitPermit {
                breaker: Arc::clone(&self.entries),
                target: target.to_owned(),
                half_open_probe: false,
                settled: false,
            }),
            EntryState::Open { opened_until } => {
                if now < *opened_until {
                    Err(opened_until.duration_since(now))
                } else {
                    *entry = EntryState::HalfOpen {
                        in_flight: 1,
                        consecutive_successes: 0,
                    };
                    Ok(CircuitPermit {
                        breaker: Arc::clone(&self.entries),
                        target: target.to_owned(),
                        half_open_probe: true,
                        settled: false,
                    })
                }
            }
            EntryState::HalfOpen { in_flight, .. } => {
                if *in_flight < self.config.half_open_max_probes {
                    *in_flight += 1;
                    Ok(CircuitPermit {
                        breaker: Arc::clone(&self.entries),
                        target: target.to_owned(),
                        half_open_probe: true,
                        settled: false,
                    })
                } else {
                    Err(Duration::from_millis(200))
                }
            }
        }
    }

    /// 上报一次出站成功，清零失败计数或推进半开恢复。
    pub fn record_success(&self, target: &str) {
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        match guard.get_mut(target) {
            Some(EntryState::Closed {
                consecutive_failures,
            }) => {
                *consecutive_failures = 0;
            }
            Some(entry @ EntryState::HalfOpen { .. }) => {
                if let EntryState::HalfOpen {
                    in_flight,
                    consecutive_successes,
                } = entry
                {
                    *in_flight = in_flight.saturating_sub(1);
                    *consecutive_successes += 1;
                    if *consecutive_successes >= self.config.success_threshold {
                        *entry = EntryState::Closed {
                            consecutive_failures: 0,
                        };
                    }
                }
            }
            _ => {}
        }
    }

    /// 上报一次出站失败，达到阈值或半开探测失败时立即打开熔断器。
    pub fn record_failure(&self, target: &str) {
        self.record_failure_at(target, Instant::now());
    }

    pub fn record_failure_at(&self, target: &str, now: Instant) {
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let entry = guard
            .entry(target.to_owned())
            .or_insert(EntryState::Closed {
                consecutive_failures: 0,
            });
        match entry {
            EntryState::Closed {
                consecutive_failures,
            } => {
                *consecutive_failures += 1;
                if *consecutive_failures >= self.config.failure_threshold {
                    *entry = EntryState::Open {
                        opened_until: now + self.config.open_duration,
                    };
                }
            }
            EntryState::HalfOpen { .. } | EntryState::Open { .. } => {
                *entry = EntryState::Open {
                    opened_until: now + self.config.open_duration,
                };
            }
        }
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
