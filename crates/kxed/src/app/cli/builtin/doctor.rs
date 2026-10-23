//! `doctor`：以命令进程启动全部 plugin，再把 `App::health_check` 各跑一次，逐行给出 PASS 或 FAIL。
//! plugin 没有单独的探测入口，它的结论是启动结果与启动后的 health：连不上依赖的 plugin 让启动失败，那一行 FAIL。

use super::redact::{scrub, secret_values};
use super::{config_error, load, short_type_name, Builtin, BuiltinFuture, BuiltinOutcome};
use crate::app::cli::exit::{SUCCESS, UNAVAILABLE};
use crate::app::health_check::{is_health_checks_plugin, probe_each, HealthCheck};
use crate::app::{App, Running};
use crate::assembly::DefaultAssembly;
use crate::plugin::PluginError;
use crate::AppErr;
use kxed_core::command::{Cell, CommandTier, Output, ParsedArgs, Table};
use serde_json::{json, Value};
use std::error::Error;

pub(super) const DOCTOR: Builtin = Builtin {
    path: &["doctor"],
    about: "Start every plugin as a command process and run each App::health_check once; prints PASS or FAIL per plugin and check, exits 0 when all pass and 69 otherwise",
    args: &[],
    optional_values: &[],
    tier: CommandTier::Boot,
    run,
};

const PASS: &str = "PASS";
const FAIL: &str = "FAIL";
const UNKNOWN: &str = "UNKNOWN";
const PLUGIN: &str = "plugin";
const HEALTH_CHECK: &str = "health_check";

/// 一行结论，`reason` 已去掉连接串里的凭据与配置里的 secret 值。
struct Verdict {
    name: String,
    kind: &'static str,
    status: &'static str,
    reason: Option<String>,
}

impl Verdict {
    fn of(name: &str, kind: &'static str, result: Result<(), String>, secrets: &[String]) -> Self {
        let (status, reason) = match result {
            Ok(()) => (PASS, None),
            Err(reason) => (FAIL, Some(scrub(&reason, secrets))),
        };
        Self {
            name: name.to_owned(),
            kind,
            status,
            reason,
        }
    }

    fn unchecked(name: &str, kind: &'static str, reason: &str) -> Self {
        Self {
            name: name.to_owned(),
            kind,
            status: UNKNOWN,
            reason: Some(reason.to_owned()),
        }
    }

    fn to_json(&self) -> Value {
        json!({ "name": self.name, "kind": self.kind, "status": self.status, "reason": self.reason })
    }
}

fn run(app: App, args: ParsedArgs) -> BuiltinFuture {
    Box::pin(doctor(app, args.has_flag("json")))
}

async fn doctor(app: App, json: bool) -> Result<BuiltinOutcome, AppErr> {
    let secrets = secret_values(&load(&app)?);
    let checks: Vec<HealthCheck> = app.health_checks.clone();
    let plugins: Vec<&'static str> = DefaultAssembly::registered_ids(app.plugins.ids())
        .into_iter()
        .map(|id| id.name())
        .collect();
    let stopped = {
        let (secrets, checks) = (secrets.clone(), checks.clone());
        move |error: &(dyn Error + 'static)| {
            let verdicts = stopped_at(error, &plugins, &checks, &secrets);
            Some(outcome(verdicts, json))
        }
    };
    let body = move |running: &Running| {
        let mut verdicts = started(running, &secrets);
        let ctx = running.app().clone();
        async move {
            let results = probe_each(&ctx, &checks).await.map_err(config_error)?;
            for (check, result) in checks.iter().zip(results) {
                verdicts.push(Verdict::of(check.name(), HEALTH_CHECK, result, &secrets));
            }
            Ok(outcome(verdicts, json))
        }
    };
    app.run_booted_with("doctor", stopped, body).await
}

/// 启动成功时每个 plugin 都已 ready；`ready` 之后自己的健康轮询报了失败的照样记 FAIL。
fn started(running: &Running, secrets: &[String]) -> Vec<Verdict> {
    running
        .plugin_statuses()
        .into_iter()
        .filter(|status| !is_health_checks_plugin(status.plugin))
        .map(|status| {
            let result = if status.ready && status.failure_count == 0 {
                Ok(())
            } else {
                Err(status.transient_reason.unwrap_or_else(|| {
                    format!("the plugin reported {} failure(s)", status.failure_count)
                }))
            };
            Verdict::of(short_type_name(status.plugin), PLUGIN, result, secrets)
        })
        .collect()
}

/// 启动停在第一个失败的 plugin 并回滚，其余 plugin 与检查没有结论，记 UNKNOWN 并写明停在哪里。
fn stopped_at(
    error: &(dyn Error + 'static),
    plugins: &[&'static str],
    checks: &[HealthCheck],
    secrets: &[String],
) -> Vec<Verdict> {
    let culprit = failed_plugin(error);
    let (name, kind) = culprit.map_or(("startup", "startup"), |plugin| {
        (short_type_name(plugin), PLUGIN)
    });
    let mut verdicts = vec![Verdict::of(name, kind, Err(error.to_string()), secrets)];
    let unchecked = format!("not checked: startup stopped at {name}");
    let others = plugins.iter().filter(|plugin| Some(**plugin) != culprit);
    verdicts.extend(
        others.map(|plugin| Verdict::unchecked(short_type_name(plugin), PLUGIN, &unchecked)),
    );
    verdicts.extend(
        checks
            .iter()
            .map(|check| Verdict::unchecked(check.name(), HEALTH_CHECK, &unchecked)),
    );
    verdicts
}

/// 沿 source 链找第一个带 plugin 名的 `PluginError`；`Rollback` 的 source 是起因 `primary`。
fn failed_plugin(error: &(dyn Error + 'static)) -> Option<&'static str> {
    let mut current = Some(error);
    while let Some(error) = current {
        let named = error
            .downcast_ref::<PluginError>()
            .and_then(|error| match error {
                PluginError::Lifecycle { plugin, .. }
                | PluginError::LifecycleTimeout { plugin, .. }
                | PluginError::TaskFailed { plugin, .. }
                | PluginError::TaskTimeout { plugin, .. } => Some(*plugin),
                _ => None,
            });
        if named.is_some() {
            return named;
        }
        current = error.source();
    }
    None
}

fn outcome(verdicts: Vec<Verdict>, json: bool) -> BuiltinOutcome {
    let passed = verdicts.iter().all(|verdict| verdict.status == PASS);
    let output = if json {
        let checks: Vec<Value> = verdicts.iter().map(Verdict::to_json).collect();
        Output::Value(json!({ "status": if passed { PASS } else { FAIL }, "checks": checks }))
    } else {
        let mut table = Table::new(["check", "kind", "status", "reason"]);
        for verdict in verdicts {
            table.push([
                Cell::from(verdict.name),
                Cell::from(verdict.kind),
                Cell::from(verdict.status),
                Cell::opt(verdict.reason),
            ]);
        }
        Output::Table(table)
    };
    BuiltinOutcome::with_code(output, if passed { SUCCESS } else { UNAVAILABLE })
}
