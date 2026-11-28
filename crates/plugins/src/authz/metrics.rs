use kxed_core::GuardName;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

const FAMILY: &str = "kxed_authz_decisions_total";

/// HTTP authorization stage 对一次非公开请求给出的结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthorizationOutcome {
    Allow,
    Deny,
    Unauthorized,
    BadRequest,
    Unavailable,
}

impl AuthorizationOutcome {
    pub const ALL: [Self; 5] = [
        Self::Allow,
        Self::Deny,
        Self::Unauthorized,
        Self::BadRequest,
        Self::Unavailable,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Deny => "deny",
            Self::Unauthorized => "unauthorized",
            Self::BadRequest => "bad_request",
            Self::Unavailable => "unavailable",
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

type Counters = [AtomicU64; 5];

/// `kxed_authz_decisions_total{guard,outcome}` 的计数；没有身份的请求记在默认 guard 下。
pub struct AuthorizationMetrics {
    default: GuardName,
    known: BTreeMap<GuardName, Counters>,
    // 非 AuthPlugin 的认证实现可能给出启动期未知的 guard，首次出现时才建计数。
    others: Mutex<BTreeMap<GuardName, Arc<Counters>>>,
}

impl AuthorizationMetrics {
    pub(crate) fn new(default: GuardName, guards: impl IntoIterator<Item = GuardName>) -> Self {
        let known = guards
            .into_iter()
            .chain([default.clone()])
            .map(|guard| (guard, Counters::default()))
            .collect();
        Self {
            default,
            known,
            others: Mutex::default(),
        }
    }

    pub(crate) fn record(&self, guard: Option<&GuardName>, outcome: AuthorizationOutcome) {
        let guard = guard.unwrap_or(&self.default);
        if let Some(counters) = self.known.get(guard) {
            counters[outcome.index()].fetch_add(1, Ordering::Relaxed);
            return;
        }
        let counters = self
            .others
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry(guard.clone())
            .or_default()
            .clone();
        counters[outcome.index()].fetch_add(1, Ordering::Relaxed);
    }

    /// 读取指定 `guard` 与 `outcome` 累计的授权裁决次数。
    pub fn decisions_total(&self, guard: &str, outcome: AuthorizationOutcome) -> u64 {
        if let Some(counters) = self.known.get(guard) {
            return counters[outcome.index()].load(Ordering::Relaxed);
        }
        self.others
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(guard)
            .map_or(0, |counters| {
                counters[outcome.index()].load(Ordering::Relaxed)
            })
    }

    /// Prometheus text；启动期已知的 guard 每个 outcome 都输出，零值也不省略。
    pub fn render_metrics(&self) -> String {
        let mut output = Self::idle_metrics();
        let others = self
            .others
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let others = others.iter().map(|(guard, counters)| (guard, &**counters));
        for (guard, counters) in self.known.iter().chain(others) {
            for outcome in AuthorizationOutcome::ALL {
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
        format!("# HELP {FAMILY} HTTP authorization decisions for non-public requests by guard and outcome.\n# TYPE {FAMILY} counter\n")
    }
}
