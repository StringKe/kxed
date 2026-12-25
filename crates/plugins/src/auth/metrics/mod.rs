pub(crate) use crate::announce;
pub(crate) mod saturation;

use crate::auth::stateful::store::timed::StoreTimeouts;
use crate::auth::{AuthGuards, UnavailableCause};
use kxed_core::GuardName;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

const FAMILY: &str = "kxed_auth_decisions_total";
const UNAVAILABLE_FAMILY: &str = "kxed_auth_unavailable_total";
const TIMEOUT_FAMILY: &str = "kxed_auth_store_timeout_total";
const RENEW_FAMILY: &str = "kxed_auth_renew_failure_total";
const EXHAUSTION_FAMILY: &str = "kxed_auth_store_pool_exhaustion_total";
const SATURATION_FAMILY: &str = "kxed_auth_login_limit_saturation_total";
const OBSERVER_DROP_FAMILY: &str = "kxed_auth_observer_drop_total";

/// HTTP 认证阶段对单次请求的裁决结果分类。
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

/// 认证记录存储调用的触发来源，对应 `kxed_auth_store_timeout_total` 的 `source` 标签。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthStoreOrigin {
    /// 前台请求与管理接口调用，超时直接映射为 503。
    Request,
    /// 后台清理、健康探测与前序 Cookie ID 退役重试。
    Background,
}

impl AuthStoreOrigin {
    pub const ALL: [Self; 2] = [Self::Request, Self::Background];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Request => "request",
            Self::Background => "background",
        }
    }
}

type Counters = [AtomicU64; 6];

/// 认证插件的运行期指标采集器与 Prometheus 文本导出入口。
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

    pub(crate) fn with_store_timeouts(mut self, guards: &AuthGuards) -> Self {
        self.timeouts = guards
            .iter()
            .map(|sessions| (sessions.guard().clone(), sessions.store_timeouts()))
            .collect();
        self
    }

    /// 读取指定 `guard` 与来源的存储操作超时累计次数；无存储或未声明的 `guard` 返回 0。
    pub fn store_timeout_total(&self, guard: &str, source: AuthStoreOrigin) -> u64 {
        self.timeouts
            .get(guard)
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

    /// 读取指定主 `guard` 与结局的 HTTP 认证裁决累计次数。
    pub fn decisions_total(&self, guard: &str, outcome: AuthOutcome) -> u64 {
        self.guards.get(guard).map_or(0, |counters| {
            counters[outcome.index()].load(Ordering::Relaxed)
        })
    }

    /// 渲染 Prometheus 文本格式指标，完整输出全部已声明 `guard`、结局与不可用原因标签（含零值）。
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
            for source in AuthStoreOrigin::ALL {
                let value = timeouts.count(source);
                let _ = writeln!(
                    output,
                    "{TIMEOUT_FAMILY}{{guard=\"{guard}\",source=\"{}\"}} {value}",
                    source.as_str()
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
        header(&mut output, OBSERVER_DROP_FAMILY);
        let _ = writeln!(
            output,
            "{OBSERVER_DROP_FAMILY} {}",
            Self::observer_drop_total()
        );
        output
    }

    /// 进程内因观察者队列满载而丢弃的认证事件总数。
    pub fn observer_drop_total() -> u64 {
        crate::auth::observer::drop_total()
    }

    /// 进程内账户表登录触达账户维度配额（`ACCOUNT_LOGIN_QUOTA`）的请求总数（`limit="account"`）。
    pub fn login_limit_saturation_total() -> u64 {
        saturation::account_count()
    }

    /// 进程内两步登录与 TOTP 确认触达 `TWO_FACTOR_QUOTA` 的请求总数（`limit="two_factor"`）。
    pub fn two_factor_limit_saturation_total() -> u64 {
        saturation::two_factor_count()
    }

    /// 进程内认证通过但活动时间续期写入失败或超出预算的累计次数。
    pub fn renew_failure_total() -> u64 {
        crate::auth::stateful::store::renew::failures()
    }

    /// 进程内 `SqlAuthStore` 健康探测在业务连接池耗尽时由专用探测连接应答成功的累计次数。
    pub fn store_pool_exhaustion_total() -> u64 {
        crate::auth::stateful::store::exhausted::count()
    }

    /// 未注册 `AuthPlugin` 时仅输出各指标族的 `# HELP` 与 `# TYPE` 声明。
    pub fn idle_metrics() -> String {
        let mut output = String::new();
        for family in [
            FAMILY,
            UNAVAILABLE_FAMILY,
            TIMEOUT_FAMILY,
            RENEW_FAMILY,
            EXHAUSTION_FAMILY,
            SATURATION_FAMILY,
            OBSERVER_DROP_FAMILY,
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
        RENEW_FAMILY => {
            "Authentication record renewals that failed while the request still succeeded."
        }
        SATURATION_FAMILY => {
            "Sign-ins that hit the account-wide or two-factor failure limit, by limit."
        }
        OBSERVER_DROP_FAMILY => {
            "Authentication events dropped because the observer queue was full."
        }
        _ => {
            "SqlAuthStore health probes answered by the probe connection because the pool was exhausted."
        }
    };
    let _ = writeln!(output, "# HELP {family} {help}");
    let _ = writeln!(output, "# TYPE {family} counter");
}
