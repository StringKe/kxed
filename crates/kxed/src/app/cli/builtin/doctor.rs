//! `doctor`：以命令进程启动全部 plugin，再把 `App::health_check` 各跑一次，逐行给出 PASS 或 FAIL。
//! plugin 没有单独的探测入口，它的结论是启动结果与启动后的 health：连不上依赖的 plugin 让启动失败，那一行 FAIL。

use super::ingress;
use super::redact::{scrub, secret_values};
use super::{
    Builtin, BuiltinFuture, BuiltinOutcome, config_error, load, optional, parse_duration_arg,
    short_type_name,
};
use crate::AppErr;
use crate::app::cli::exit::{SUCCESS, UNAVAILABLE};
use crate::app::health_check::{HealthCheck, is_health_checks_plugin, probe_each};
use crate::app::{App, Running};
use crate::assembly::DefaultAssembly;
use crate::plugin::PluginError;
use kxed_core::command::{
    ArgKind, ArgSpec, Cell, CommandTier, Output, ParsedArgs, Table, usage_error,
};
use serde_json::{Value, json};
use std::error::Error;

const URL_ARG: &str = "url";
const WS_PATH_ARG: &str = "ws-path";
const SSE_PATH_ARG: &str = "sse-path";
const ORIGIN_ARG: &str = "origin";
const TIMEOUT_ARG: &str = "timeout";

const DOCTOR_ARGS: &[ArgSpec] = &[
    optional(
        URL_ARG,
        ArgKind::Value,
        "Public or proxy entry URL (http:// or https://) to run ingress HTTP/WebSocket/Origin self-checks",
        "URL",
    ),
    optional(
        WS_PATH_ARG,
        ArgKind::Value,
        "WebSocket upgrade path to probe with --url (default: /_livecell)",
        "PATH",
    ),
    optional(
        SSE_PATH_ARG,
        ArgKind::Value,
        "SSE stream path to probe with --url (default: /_livecell/stream)",
        "PATH",
    ),
    optional(
        ORIGIN_ARG,
        ArgKind::Value,
        "Override Origin header sent during --url WebSocket checks",
        "ORIGIN",
    ),
    optional(
        TIMEOUT_ARG,
        ArgKind::Value,
        "Per-request timeout for --url ingress probes (default: 10s)",
        "DURATION",
    ),
];

pub(super) const DOCTOR: Builtin = Builtin {
    path: &["doctor"],
    about: "Run plugin health checks once, or probe public CDN/proxy ingress when --url is given; exits 69 on any FAIL",
    args: DOCTOR_ARGS,
    optional_values: &[],
    tier: CommandTier::Boot,
    run,
};

const PASS: &str = "PASS";
const FAIL: &str = "FAIL";
const UNKNOWN: &str = "UNKNOWN";
const CONFIG: &str = "config";
const PLUGIN: &str = "plugin";
const HEALTH_CHECK: &str = "health_check";

/// 一行结论，`reason` 已去掉连接串里的凭据与配置里的 secret 值。
struct Verdict {
    name: String,
    kind: &'static str,
    status: &'static str,
    reason: Option<String>,
    remediation: Option<String>,
}

impl Verdict {
    fn of(name: &str, kind: &'static str, result: Result<(), String>, secrets: &[String]) -> Self {
        let (status, reason, remediation) = match result {
            Ok(()) => (PASS, None, None),
            Err(reason) => {
                let scrubbed = scrub(&reason, secrets);
                let remediation = remediation_for(&scrubbed).map(str::to_owned);
                (FAIL, Some(scrubbed), remediation)
            }
        };
        Self {
            name: name.to_owned(),
            kind,
            status,
            reason,
            remediation,
        }
    }

    fn unchecked(name: &str, kind: &'static str, reason: &str) -> Self {
        Self {
            name: name.to_owned(),
            kind,
            status: UNKNOWN,
            reason: Some(reason.to_owned()),
            remediation: None,
        }
    }

    fn config_summary(report: &crate::config::ConfigReport, secrets: &[String]) -> Self {
        if report.is_ok() {
            let reason = if report.hints.is_empty() {
                Some("static configuration passed".to_owned())
            } else {
                Some(format!(
                    "static configuration passed ({} hint(s): {})",
                    report.hints.len(),
                    scrub(&report.hints.join("; "), secrets)
                ))
            };
            Self {
                name: "config_check".to_owned(),
                kind: CONFIG,
                status: PASS,
                reason,
                remediation: None,
            }
        } else {
            Self {
                name: "config_check".to_owned(),
                kind: CONFIG,
                status: FAIL,
                reason: Some(scrub(&report.errors.join("; "), secrets)),
                remediation: Some("run `config check` for the full static report".to_owned()),
            }
        }
    }

    fn display_reason(&self) -> Option<String> {
        match (&self.reason, &self.remediation) {
            (Some(reason), Some(remediation)) => Some(format!("{reason} (hint: {remediation})")),
            (Some(reason), None) => Some(reason.clone()),
            (None, Some(remediation)) => Some(format!("hint: {remediation}")),
            (None, None) => None,
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "name": self.name,
            "kind": self.kind,
            "status": self.status,
            "reason": self.reason,
            "remediation": self.remediation,
        })
    }
}

fn remediation_for(reason: &str) -> Option<&'static str> {
    let lower = reason.to_ascii_lowercase();
    if lower.contains("connection refused") {
        Some("verify the database/service is running and check host/port in its URL")
    } else if lower.contains("authentication failed") {
        Some("verify the username and password in the connection URL")
    } else if lower.contains("database does not exist") {
        Some("create the target database or fix the database name in database.url")
    } else if lower.contains("cannot open database file") {
        Some("ensure the SQLite directory exists or add `?mode=rwc` to database.url")
    } else if lower.contains("read-only") {
        Some("point database.url at a writable primary or set database.require_writable = false")
    } else if lower.contains("tls handshake failed") {
        Some("check TLS certificates, CA trust, and sslmode in the connection URL")
    } else if lower.contains("timed out") {
        Some("check network reachability, firewall rules, and startup/health timeouts")
    } else {
        None
    }
}

fn run(app: App, args: ParsedArgs) -> BuiltinFuture {
    Box::pin(async move {
        let json = args.has_flag("json");
        let url: Option<String> = args
            .value(URL_ARG)
            .map_err(|error| usage_error(error.to_string()))?;
        if let Some(raw_url) = url.filter(|value| !value.is_empty()) {
            let ws_path: Option<String> = args
                .value(WS_PATH_ARG)
                .map_err(|error| usage_error(error.to_string()))?;
            let sse_path: Option<String> = args
                .value(SSE_PATH_ARG)
                .map_err(|error| usage_error(error.to_string()))?;
            let origin: Option<String> = args
                .value(ORIGIN_ARG)
                .map_err(|error| usage_error(error.to_string()))?;
            let timeout = parse_duration_arg(&args, TIMEOUT_ARG, ingress::DEFAULT_TIMEOUT)?;
            drop(app);
            return ingress::run_ingress_doctor(
                &raw_url,
                ws_path.as_deref(),
                sse_path.as_deref(),
                origin.as_deref(),
                timeout,
                json,
            )
            .await;
        }
        Box::pin(doctor(app, json)).await
    })
}

async fn doctor(app: App, json: bool) -> Result<BuiltinOutcome, AppErr> {
    let secrets = secret_values(&load(&app)?);
    let config_summary = Verdict::config_summary(&app.check_config(), &secrets);
    let checks: Vec<HealthCheck> = app.health_checks.clone();
    let plugins: Vec<&'static str> = DefaultAssembly::registered_ids(app.plugins.ids())
        .into_iter()
        .map(|id| id.name())
        .collect();
    let stopped = {
        let (secrets, checks) = (secrets.clone(), checks.clone());
        move |error: &(dyn Error + 'static)| {
            let verdicts = stopped_at(error, &plugins, &checks, &secrets, config_summary);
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

/// 启动停在第一个失败的 plugin 并回滚，其余 plugin 与检查没有结论，记 UNKNOWN 并写明停在哪里；同时附带静态配置预检摘要。
fn stopped_at(
    error: &(dyn Error + 'static),
    plugins: &[&'static str],
    checks: &[HealthCheck],
    secrets: &[String],
    config_summary: Verdict,
) -> Vec<Verdict> {
    let culprit = failed_plugin(error);
    let (name, kind) = culprit.map_or(("startup", "startup"), |plugin| {
        (short_type_name(plugin), PLUGIN)
    });
    let mut verdicts = vec![
        Verdict::of(name, kind, Err(error.to_string()), secrets),
        config_summary,
    ];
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
            let reason = verdict.display_reason();
            table.push([
                Cell::from(verdict.name),
                Cell::from(verdict.kind),
                Cell::from(verdict.status),
                Cell::opt(reason),
            ]);
        }
        Output::Table(table)
    };
    BuiltinOutcome::with_code(output, if passed { SUCCESS } else { UNAVAILABLE })
}
