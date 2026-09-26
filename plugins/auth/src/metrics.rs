use kxed_core::GuardName;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};

const FAMILY: &str = "kxed_auth_decisions_total";

/// HTTP authentication stage 对一次请求给出的结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthOutcome {
    Authenticated,
    Anonymous,
    Unauthorized,
    Conflict,
    BadRequest,
    Unavailable,
}

impl AuthOutcome {
    pub const ALL: [Self; 6] = [
        Self::Authenticated,
        Self::Anonymous,
        Self::Unauthorized,
        Self::Conflict,
        Self::BadRequest,
        Self::Unavailable,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Authenticated => "authenticated",
            Self::Anonymous => "anonymous",
            Self::Unauthorized => "unauthorized",
            Self::Conflict => "conflict",
            Self::BadRequest => "bad_request",
            Self::Unavailable => "unavailable",
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

type Counters = [AtomicU64; 6];

/// `kxed_auth_decisions_total{guard,outcome}`；guard 是请求路径的 primary guard，集合在启动时固定。
pub struct AuthMetrics {
    default: GuardName,
    guards: BTreeMap<GuardName, Counters>,
}

impl AuthMetrics {
    pub(crate) fn new(default: GuardName, guards: impl IntoIterator<Item = GuardName>) -> Self {
        let guards = guards
            .into_iter()
            .chain([default.clone()])
            .map(|guard| (guard, Counters::default()))
            .collect();
        Self { default, guards }
    }

    pub(crate) fn record(&self, guard: Option<&GuardName>, outcome: AuthOutcome) {
        let counters = guard
            .and_then(|guard| self.guards.get(guard))
            .or_else(|| self.guards.get(&self.default));
        if let Some(counters) = counters {
            counters[outcome.index()].fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn count(&self, guard: &str, outcome: AuthOutcome) -> u64 {
        self.guards.get(guard).map_or(0, |counters| {
            counters[outcome.index()].load(Ordering::Relaxed)
        })
    }

    /// Prometheus text；每个 guard 的每个 outcome 都输出，零值也不省略。
    pub fn render_metrics(&self) -> String {
        let mut output = Self::idle_metrics();
        for (guard, counters) in &self.guards {
            for outcome in AuthOutcome::ALL {
                let value = counters[outcome.index()].load(Ordering::Relaxed);
                let _ = writeln!(
                    output,
                    "{FAMILY}{{guard=\"{guard}\",outcome=\"{}\"}} {value}",
                    outcome.as_str()
                );
            }
        }
        output
    }

    /// 未注册 plugin 时只输出 family 声明，没有可枚举的 guard。
    pub fn idle_metrics() -> String {
        format!("# TYPE {FAMILY} counter\n")
    }
}
