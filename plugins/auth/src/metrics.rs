use crate::stateful::store::timed::StoreTimeouts;
use crate::{AuthGuards, UnavailableCause};
use kxed_core::GuardName;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

const FAMILY: &str = "kxed_auth_decisions_total";
const UNAVAILABLE_FAMILY: &str = "kxed_auth_unavailable_total";
const TIMEOUT_FAMILY: &str = "kxed_auth_store_timeout_total";
const RENEW_FAMILY: &str = "kxed_auth_renew_failure_total";
const EXHAUSTION_FAMILY: &str = "kxed_auth_store_pool_exhaustion_total";
const SATURATION_FAMILY: &str = "kxed_auth_login_limit_saturation_total";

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
    timeouts: BTreeMap<GuardName, Arc<StoreTimeouts>>,
}

impl AuthMetrics {
    pub(crate) fn new(default: GuardName, guards: impl IntoIterator<Item = GuardName>) -> Self {
        let guards = guards
            .into_iter()
            .chain([default.clone()])
            .map(|guard| (guard, Counters::default()))
            .collect();
        Self {
            default,
            guards,
            timeouts: BTreeMap::new(),
        }
    }

    /// 只有带认证记录存储的 guard 有存储超时计数。
    pub(crate) fn with_store_timeouts(mut self, guards: &AuthGuards) -> Self {
        self.timeouts = guards
            .iter()
            .map(|sessions| (sessions.guard().clone(), sessions.store_timeouts()))
            .collect();
        self
    }

    /// `source` 为 `request`（请求与管理 API）或 `background`（后台清理、存储健康探测与旧 cookie ID 重试）。
    pub fn store_timeout_total(&self, guard: impl AsRef<str>, source: &str) -> u64 {
        self.timeouts
            .get(guard.as_ref())
            .map_or(0, |timeouts| timeouts.count(source))
    }

    pub(crate) fn record(&self, guard: Option<&GuardName>, outcome: AuthOutcome) {
        let counters = guard
            .and_then(|guard| self.guards.get(guard))
            .or_else(|| self.guards.get(&self.default));
        if let Some(counters) = counters {
            counters[outcome.index()].fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn decisions_total(&self, guard: impl AsRef<str>, outcome: AuthOutcome) -> u64 {
        self.guards.get(guard.as_ref()).map_or(0, |counters| {
            counters[outcome.index()].load(Ordering::Relaxed)
        })
    }

    /// Prometheus text；每个 guard 的每个 outcome 与每个 unavailable cause 都输出，零值也不省略。
    pub fn render_metrics(&self) -> String {
        let mut output = String::new();
        header(&mut output, FAMILY);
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
        header(&mut output, UNAVAILABLE_FAMILY);
        for cause in UnavailableCause::ALL {
            let _ = writeln!(
                output,
                "{UNAVAILABLE_FAMILY}{{reason=\"{cause}\"}} {}",
                cause.unavailable_total()
            );
        }
        header(&mut output, TIMEOUT_FAMILY);
        for (guard, timeouts) in &self.timeouts {
            for path in StoreTimeouts::PATHS {
                let value = timeouts.count(path);
                let _ = writeln!(
                    output,
                    "{TIMEOUT_FAMILY}{{guard=\"{guard}\",source=\"{path}\"}} {value}"
                );
            }
        }
        header(&mut output, RENEW_FAMILY);
        let _ = writeln!(output, "{RENEW_FAMILY} {}", Self::renew_failure_total());
        header(&mut output, EXHAUSTION_FAMILY);
        let _ = writeln!(
            output,
            "{EXHAUSTION_FAMILY} {}",
            Self::store_pool_exhaustion_total()
        );
        header(&mut output, SATURATION_FAMILY);
        for (limit, value) in [
            ("account", Self::login_limit_saturation_total()),
            ("two_factor", Self::two_factor_limit_saturation_total()),
        ] {
            let _ = writeln!(output, "{SATURATION_FAMILY}{{limit=\"{limit}\"}} {value}");
        }
        output
    }

    /// 进程内 `with_accounts()` 账户表登录撞上账户维度额度（`ACCOUNT_LOGIN_QUOTA`）的请求数，指标的 `limit="account"`。
    pub fn login_limit_saturation_total() -> u64 {
        crate::saturation::ACCOUNT.count()
    }

    /// 进程内两步登录第二步与 TOTP 确认撞上 `TWO_FACTOR_QUOTA` 的请求数，指标的 `limit="two_factor"`。
    pub fn two_factor_limit_saturation_total() -> u64 {
        crate::saturation::TWO_FACTOR.count()
    }

    /// 进程内续期写入失败或超出预算、认证仍然成功的次数。
    pub fn renew_failure_total() -> u64 {
        crate::stateful::store::renew::failures()
    }

    /// 进程内 `SqlAuthStore` 健康探测取不到业务池连接、由探测连接应答成功的次数。
    pub fn store_pool_exhaustion_total() -> u64 {
        crate::stateful::store::exhausted::count()
    }

    /// 未注册 plugin 时只输出 family 声明，没有可枚举的 guard。
    pub fn idle_metrics() -> String {
        let mut output = String::new();
        for family in [
            FAMILY,
            UNAVAILABLE_FAMILY,
            TIMEOUT_FAMILY,
            RENEW_FAMILY,
            EXHAUSTION_FAMILY,
            SATURATION_FAMILY,
        ] {
            header(&mut output, family);
        }
        output
    }
}

fn header(output: &mut String, family: &str) {
    let help = match family {
        FAMILY => "HTTP authentication results by primary guard and outcome.",
        UNAVAILABLE_FAMILY => "Authentication unavailable results by reason.",
        TIMEOUT_FAMILY => "Authentication store operations that exceeded their timeout.",
        RENEW_FAMILY => "Authentication record renewals that failed while the request still succeeded.",
        SATURATION_FAMILY => "Sign-ins that hit the account-wide or two-factor failure limit, by limit.",
        _ => "SqlAuthStore health probes answered by the probe connection because the pool was exhausted.",
    };
    let _ = writeln!(output, "# HELP {family} {help}");
    let _ = writeln!(output, "# TYPE {family} counter");
}
