//! 内建运维命令 `./<app> probe ready` 与 `./<app> probe live`：免 `curl` 原生探测 `/readyz` 与 `/healthz`。

use super::{Builtin, BuiltinFuture, BuiltinOutcome, flag, optional, parse_duration_arg};
use crate::AppErr;
use crate::app::App;
use crate::app::cli::local_http;
use kxed_core::command::{ArgKind, CommandTier, Output, ParsedArgs, Record, usage_error};
use kxed_core::http::{Method, StatusCode};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

const ADDR: &str = "addr";
const WAIT: &str = "wait";
const TIMEOUT: &str = "timeout";
const INTERVAL: &str = "interval";

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(3);
const DEFAULT_WAIT_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_INTERVAL: Duration = Duration::from_millis(200);
const BODY_LIMIT: usize = 64 * 1024;

pub(super) const READY: Builtin = Builtin {
    path: &["probe", "ready"],
    about: "Probe /readyz on the running process; exits 0 on HTTP 200 and 69 otherwise",
    args: PROBE_ARGS,
    optional_values: &[],
    tier: CommandTier::Offline,
    run: run_ready,
};

pub(super) const LIVE: Builtin = Builtin {
    path: &["probe", "live"],
    about: "Probe /healthz on the running process; exits 0 on HTTP 200 and 69 otherwise",
    args: PROBE_ARGS,
    optional_values: &[],
    tier: CommandTier::Offline,
    run: run_live,
};

const PROBE_ARGS: &[kxed_core::command::ArgSpec] = &[
    optional(
        ADDR,
        ArgKind::Value,
        "Target address HOST:PORT; defaults to server.addr_file, server.management.bind or server.http.bind",
        "HOST:PORT",
    ),
    flag(
        WAIT,
        "Keep polling until the probe returns HTTP 200 or --timeout elapses",
    ),
    optional(
        TIMEOUT,
        ArgKind::Value,
        "Request timeout, or total wait budget with --wait (default: 3s, or 30s with --wait)",
        "DURATION",
    ),
    optional(
        INTERVAL,
        ArgKind::Value,
        "Polling interval when --wait is set (default: 200ms)",
        "DURATION",
    ),
];

fn run_ready(app: App, args: ParsedArgs) -> BuiltinFuture {
    Box::pin(probe(app, args, "/readyz"))
}

fn run_live(app: App, args: ParsedArgs) -> BuiltinFuture {
    Box::pin(probe(app, args, "/healthz"))
}

async fn probe(app: App, args: ParsedArgs, path: &'static str) -> Result<BuiltinOutcome, AppErr> {
    let explicit: Option<String> = args
        .value(ADDR)
        .map_err(|error| usage_error(error.to_string()))?;
    let wait = args.has_flag(WAIT);
    let default_timeout = if wait {
        DEFAULT_WAIT_TIMEOUT
    } else {
        DEFAULT_TIMEOUT
    };
    let timeout = parse_duration_arg(&args, TIMEOUT, default_timeout)?;
    let interval = parse_duration_arg(&args, INTERVAL, DEFAULT_INTERVAL)?;
    if interval.is_zero() {
        return Err(usage_error("--interval must be greater than 0"));
    }

    let fallback = explicit
        .as_deref()
        .filter(|value| !value.is_empty())
        .is_none()
        .then(|| local_http::local_probe_addr(&app))
        .transpose()?;
    drop(app);
    let addr = local_http::resolve_target(explicit.as_deref(), fallback).await?;

    let started = Instant::now();
    let deadline = started + timeout;
    loop {
        let req_timeout = deadline
            .saturating_duration_since(Instant::now())
            .max(Duration::from_millis(50))
            .min(DEFAULT_TIMEOUT);
        let attempt = probe_once(addr, path, req_timeout).await;
        match attempt {
            Ok(outcome) if outcome.ok => {
                let record = Record::new()
                    .field("addr", addr.to_string())
                    .field("path", path)
                    .field("ready", true)
                    .field("status", outcome.status.as_u16() as u64)
                    .field("reasons", Vec::<String>::new())
                    .field("elapsed_ms", started.elapsed().as_millis() as u64);
                return Ok(BuiltinOutcome::ok(Output::from(record)));
            }
            other => {
                let Some(remaining) = wait
                    .then(|| deadline.checked_duration_since(Instant::now()))
                    .flatten()
                else {
                    return match other {
                        Ok(attempt) => {
                            let reasons = if attempt.reasons.is_empty() {
                                vec![format!("expected HTTP 200, got {}", attempt.status)]
                            } else {
                                attempt.reasons
                            };
                            let record = Record::new()
                                .field("addr", addr.to_string())
                                .field("path", path)
                                .field("ready", false)
                                .field("status", attempt.status.as_u16() as u64)
                                .field("reasons", reasons)
                                .field("elapsed_ms", started.elapsed().as_millis() as u64);
                            Ok(BuiltinOutcome::with_code(
                                Output::from(record),
                                crate::app::cli::exit::UNAVAILABLE,
                            ))
                        }
                        Err(error) => Err(probe_error(addr, path, error)),
                    };
                };
                tokio::time::sleep(interval.min(remaining)).await;
            }
        }
    }
}

struct ProbeAttempt {
    ok: bool,
    status: StatusCode,
    reasons: Vec<String>,
}

async fn probe_once(
    addr: SocketAddr,
    path: &str,
    timeout: Duration,
) -> Result<ProbeAttempt, String> {
    let reply = local_http::request(Method::GET, addr, path, timeout, BODY_LIMIT).await?;
    if reply.status == StatusCode::OK {
        return Ok(ProbeAttempt {
            ok: true,
            status: reply.status,
            reasons: Vec::new(),
        });
    }
    let body = String::from_utf8_lossy(&reply.body);
    let reasons = parse_reasons(&body);
    Ok(ProbeAttempt {
        ok: false,
        status: reply.status,
        reasons,
    })
}

fn parse_reasons(body: &str) -> Vec<String> {
    let reasons: Vec<String> = body
        .lines()
        .filter_map(|line| line.strip_prefix("reason: ").map(str::trim))
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    if !reasons.is_empty() {
        return reasons;
    }
    let trimmed = body.trim();
    if trimmed.is_empty() {
        Vec::new()
    } else {
        vec![trimmed.to_owned()]
    }
}

fn probe_error(addr: SocketAddr, path: &str, error: String) -> AppErr {
    AppErr::new(
        StatusCode::SERVICE_UNAVAILABLE,
        format!("{path} on {addr} failed: {error}"),
    )
}
