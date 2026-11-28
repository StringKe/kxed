//! `App::health_check`：应用自己的依赖探测进入 `/readyz`，不必为一次探测写 Plugin。
//! 去抖与 `RedisPlugin`、`SeaOrmPlugin` 的健康轮询同一条规则（`HealthGate`），只摘负载均衡流量，不关闭 admission。

use super::App;
use crate::plugin::{
    HealthGate, HealthVerdict, Plugin, PluginActivation, PluginHealth, PluginResult, PluginRun,
    PluginStopToken,
};
use crate::{AppCtx, AppErr};
use futures_util::future::BoxFuture;
use futures_util::FutureExt;
use kxed_core::command::CommandProcess;
use kxed_core::{ConfigError, ConfigSection};
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

const MAX_NAME_BYTES: usize = 64;
const EVERY_FLOOR: Duration = Duration::from_millis(100);
const EVERY_CEILING: Duration = Duration::from_secs(3600);

type Check = Arc<dyn Fn(AppCtx) -> BoxFuture<'static, Result<(), AppErr>> + Send + Sync>;

#[derive(Clone)]
pub(crate) struct HealthCheck {
    name: String,
    check: Check,
    every: Option<Duration>,
}

impl HealthCheck {
    pub(crate) fn name(&self) -> &str {
        &self.name
    }
}

/// `doctor` 把登记的检查各跑一次，单次受 `health_checks.timeout` 约束；没有检查时不读这个 section。
pub(crate) async fn probe_each(
    ctx: &AppCtx,
    checks: &[HealthCheck],
) -> Result<Vec<Result<(), String>>, ConfigError> {
    if checks.is_empty() {
        return Ok(Vec::new());
    }
    let timeout = ctx.config::<HealthChecksConfig>()?.timeout;
    let probes = checks
        .iter()
        .map(|check| probe(&check.check, ctx.clone(), timeout));
    Ok(futures_util::future::join_all(probes).await)
}

/// 框架为 `App::health_check` 注册的内部宿主 plugin：`doctor` 已逐项展开各检查项，跳过该宿主条目。
pub(crate) fn is_health_checks_plugin(name: &str) -> bool {
    name == std::any::type_name::<HealthChecks>()
}

/// panic 按一次失败计：检查自身的缺陷不能让轮询它的 service task 退出，否则会被当成终局失败让进程退出。
async fn probe(check: &Check, ctx: AppCtx, timeout: Duration) -> Result<(), String> {
    let ctx = ctx.with_deadline(Instant::now() + timeout);
    let call = AssertUnwindSafe(async { check(ctx).await }).catch_unwind();
    match tokio::time::timeout(timeout, call).await {
        Ok(Ok(Ok(()))) => Ok(()),
        Ok(Ok(Err(error))) => Err(error.to_string()),
        Ok(Err(_)) => Err("the check panicked".to_owned()),
        Err(_) => Err(format!("the check timed out after {timeout:?}")),
    }
}

impl App {
    /// 登记一项就绪检查：全部 plugin 启动后每隔 `health_checks.interval` 调用一次 `check`，单次受 `health_checks.timeout` 约束；
    /// 连续 `health_checks.failure_threshold` 次返回 `Err`、超时或 panic 后 `/readyz` 503 并列出 `health check <name>`，一次成功即恢复。
    /// 名字要 1 到 64 个可见 ASCII 字符且不重复，否则 `start` 失败；名字会出现在探针正文里，不要放依赖地址；单项要不同间隔用 [`App::health_check_every`]。
    pub fn health_check<F, Fut>(self, name: impl Into<String>, check: F) -> Self
    where
        F: Fn(AppCtx) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), AppErr>> + Send + 'static,
    {
        self.register_health_check("health_check", name.into(), None, check)
    }

    /// 同 [`App::health_check`]，但这一项以 `every` 为探测间隔，覆盖 `health_checks.interval`；超时与失败阈值仍用全局值。
    /// `every` 是一次探测结束到下一次开始之间的等待，要在 100ms 到 1h 之间，否则 `start` 失败。
    pub fn health_check_every<F, Fut>(
        self,
        name: impl Into<String>,
        every: Duration,
        check: F,
    ) -> Self
    where
        F: Fn(AppCtx) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), AppErr>> + Send + 'static,
    {
        self.register_health_check("health_check_every", name.into(), Some(every), check)
    }

    fn register_health_check<F, Fut>(
        mut self,
        method: &str,
        name: String,
        every: Option<Duration>,
        check: F,
    ) -> Self
    where
        F: Fn(AppCtx) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), AppErr>> + Send + 'static,
    {
        let invalid = valid_name(&name, &self.health_checks)
            .err()
            .or_else(|| every.and_then(invalid_every));
        if let Some(reason) = invalid {
            self.startup_errors
                .push(format!("App::{method}({name:?}) {reason}"));
            return self;
        }
        let check: Check = Arc::new(move |ctx| check(ctx).boxed());
        self.health_checks.push(HealthCheck { name, check, every });
        self
    }

    pub(super) fn register_health_checks(&mut self) {
        if !self.health_checks.is_empty() {
            let checks = std::mem::take(&mut self.health_checks);
            self.plugins.register(HealthChecks { checks });
        }
    }
}

fn valid_name(name: &str, registered: &[HealthCheck]) -> Result<(), &'static str> {
    let visible = name.bytes().all(|byte| byte.is_ascii_graphic());
    if name.is_empty() || name.len() > MAX_NAME_BYTES || !visible {
        return Err("needs a name of 1 to 64 visible ASCII characters");
    }
    if registered.iter().any(|check| check.name == name) {
        return Err("was called more than once; each health check takes a unique name");
    }
    Ok(())
}

fn invalid_every(every: Duration) -> Option<&'static str> {
    (!(EVERY_FLOOR..=EVERY_CEILING).contains(&every))
        .then_some("needs an interval between 100ms and 1h")
}

/// `health_checks.*`：全部 `App::health_check` 共用的探测节奏；没有登记检查时不读。
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HealthChecksConfig {
    #[serde(with = "kxed_duration")]
    interval: Duration,
    #[serde(with = "kxed_duration")]
    timeout: Duration,
    failure_threshold: u32,
}

kxed_core::config_section!(HealthChecksConfig);

impl ConfigSection for HealthChecksConfig {
    const NAMESPACE: &'static str = "health_checks";

    fn defaults() -> serde_json::Value {
        serde_json::json!({ "interval": "10s", "timeout": "5s", "failure_threshold": 3 })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        let namespace = Self::NAMESPACE;
        let (floor, ceiling) = (Duration::from_millis(100), Duration::from_secs(3600));
        ConfigError::ensure_duration_range(namespace, "interval", self.interval, floor, ceiling)?;
        let timeout_floor = Duration::from_millis(10);
        ConfigError::ensure_duration_range(
            namespace,
            "timeout",
            self.timeout,
            timeout_floor,
            self.interval,
        )?;
        ConfigError::ensure_range(
            namespace,
            "failure_threshold",
            u64::from(self.failure_threshold),
            1,
            100,
        )
    }
}

struct HealthChecks {
    checks: Vec<HealthCheck>,
}

/// 名字由应用起、不含依赖地址，所以 `/readyz` 可以逐项列出；失败原文只进日志。
pub(crate) struct HealthCheckReport {
    names: Vec<String>,
    degraded: Mutex<Vec<bool>>,
    health: PluginHealth,
}

impl HealthCheckReport {
    pub(crate) fn failing(&self) -> Vec<String> {
        let degraded = self.degraded.lock().unwrap_or_else(PoisonError::into_inner);
        self.names
            .iter()
            .zip(degraded.iter())
            .filter(|(_, degraded)| **degraded)
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// 在同一把锁里改标记并汇总，两项检查同时翻转时最后写入的 readiness 与标记一致。
    fn record(&self, index: usize, degraded: bool) {
        let mut flags = self.degraded.lock().unwrap_or_else(PoisonError::into_inner);
        flags[index] = degraded;
        let failing: Vec<&str> = self
            .names
            .iter()
            .zip(flags.iter())
            .filter_map(|(name, degraded)| degraded.then_some(name.as_str()))
            .collect();
        if failing.is_empty() {
            self.health.ready();
        } else {
            self.health
                .not_ready_soft(format!("health checks failing: {}", failing.join(", ")));
        }
    }
}

impl Plugin for HealthChecks {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let names: Vec<String> = self.checks.iter().map(|check| check.name.clone()).collect();
        let degraded = Mutex::new(vec![false; names.len()]);
        let health = ctx.health();
        ctx.provide(HealthCheckReport {
            names,
            degraded,
            health,
        })?;
        Ok(())
    }

    /// 命令进程不对外提供 `/readyz`，不轮询；`doctor` 自己把每个检查跑一次。
    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        if CommandProcess::is_active(&ctx.app_state()) {
            return Ok(());
        }
        let section = ctx.config::<HealthChecksConfig>()?;
        let report = ctx.require_state::<HealthCheckReport>()?;
        for (index, check) in self.checks.iter().enumerate() {
            let watch = Watch {
                index,
                name: check.name.clone(),
                check: check.check.clone(),
                report: report.clone(),
                ctx: AppCtx::new(ctx.app_state()),
                activation: ctx.activation(),
                stop: ctx.stop_token(),
                interval: check.every.unwrap_or(section.interval),
                timeout: section.timeout,
                gate: HealthGate::new(section.failure_threshold),
            };
            ctx.spawn(format!("health-check-{}", check.name), watch.run())?;
        }
        Ok(())
    }
}

struct Watch {
    index: usize,
    name: String,
    check: Check,
    report: Arc<HealthCheckReport>,
    ctx: AppCtx,
    activation: PluginActivation,
    stop: PluginStopToken,
    interval: Duration,
    timeout: Duration,
    gate: HealthGate,
}

impl Watch {
    /// 等全图 Active 再探测：ready 阶段其他 plugin 的连接可能还没就绪，提前探测只会多记一次失败。
    async fn run(mut self) -> PluginResult {
        tokio::select! {
            () = self.stop.cancelled() => return Ok(()),
            active = self.activation.is_activated() => if !active {
                self.stop.cancelled().await;
                return Ok(());
            },
        }
        loop {
            let outcome = tokio::select! {
                () = self.stop.cancelled() => return Ok(()),
                outcome = probe(&self.check, self.ctx.clone(), self.timeout) => outcome,
            };
            self.apply(outcome);
            tokio::select! {
                () = self.stop.cancelled() => return Ok(()),
                () = tokio::time::sleep(self.interval) => {}
            }
        }
    }

    fn apply(&mut self, outcome: Result<(), String>) {
        let was_degraded = self.gate.is_degraded();
        let check = self.name.as_str();
        match (self.gate.record(outcome.is_ok()), outcome) {
            (Some(HealthVerdict::Ready), _) => {
                tracing::info!(check, "health check recovered; /readyz is restored");
                self.report.record(self.index, false);
            }
            (Some(HealthVerdict::NotReady), Err(error)) => {
                tracing::warn!(check, error = %error, "health check reached the failure threshold; /readyz answers 503");
                self.report.record(self.index, true);
            }
            (None, Err(error)) if was_degraded => {
                tracing::debug!(check, error = %error, "health check still failing");
            }
            (None, Err(error)) => tracing::warn!(check, error = %error, "health check failed"),
            (_, Ok(())) => {}
        }
    }
}
