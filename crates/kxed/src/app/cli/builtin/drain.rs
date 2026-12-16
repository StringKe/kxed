//! 内建运维命令 `./<app> drain`：触发或查询本机管理端口的 `/drain/tasks`，可选 `--wait` 轮询至在途任务归零。

use super::{flag, optional, parse_duration_arg, Builtin, BuiltinFuture, BuiltinOutcome};
use crate::app::cli::local_http;
use crate::app::App;
use crate::AppErr;
use axum::http::{Method, StatusCode};
use kxed_core::command::{usage_error, ArgKind, CommandTier, Output, ParsedArgs, Record};
use kxed_runtime::task::TaskDrainStatus;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

const ADDR: &str = "addr";
const WAIT: &str = "wait";
const STATUS: &str = "status";
const RESUME: &str = "resume";
const ALLOW_SHUTTING_DOWN: &str = "allow-shutting-down";
const TIMEOUT: &str = "timeout";
const INTERVAL: &str = "interval";

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_INTERVAL: Duration = Duration::from_millis(200);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const BODY_LIMIT: usize = 64 * 1024;
const DRAIN_PATH: &str = "/drain/tasks";

pub(super) const DRAIN: Builtin = Builtin {
    path: &["drain"],
    about: "Trigger task pre-drain on the running process management port and optionally wait until in-flight tasks finish",
    args: &[
        optional(
            ADDR,
            ArgKind::Value,
            "Management address HOST:PORT; defaults to server.addr_file or server.management.bind",
            "HOST:PORT",
        ),
        flag(WAIT, "Poll GET /drain/tasks until in_flight reaches 0"),
        flag(STATUS, "Query GET /drain/tasks without starting drain"),
        flag(
            RESUME,
            "Resume task claiming via DELETE /drain/tasks after a failed rollout",
        ),
        flag(
            ALLOW_SHUTTING_DOWN,
            "Treat HTTP 409 (process already shutting down) as success (exit 0) when --resume is set",
        ),
        optional(
            TIMEOUT,
            ArgKind::Value,
            "Maximum duration to wait when --wait is set (default: 30s)",
            "DURATION",
        ),
        optional(
            INTERVAL,
            ArgKind::Value,
            "Polling interval when --wait is set (default: 200ms)",
            "DURATION",
        ),
    ],
    optional_values: &[],
    tier: CommandTier::Offline,
    run,
};

fn run(app: App, args: ParsedArgs) -> BuiltinFuture {
    Box::pin(drain(app, args))
}

async fn drain(app: App, args: ParsedArgs) -> Result<BuiltinOutcome, AppErr> {
    let explicit: Option<String> = args
        .value(ADDR)
        .map_err(|error| usage_error(error.to_string()))?;
    let wait = args.has_flag(WAIT);
    let status_only = args.has_flag(STATUS);
    let resume = args.has_flag(RESUME);
    let allow_shutting_down = args.has_flag(ALLOW_SHUTTING_DOWN);
    if resume && (wait || status_only) {
        return Err(usage_error(
            "--resume cannot be combined with --wait or --status",
        ));
    }
    if allow_shutting_down && !resume {
        return Err(usage_error("--allow-shutting-down requires --resume"));
    }
    let timeout = parse_duration_arg(&args, TIMEOUT, DEFAULT_TIMEOUT)?;
    let interval = parse_duration_arg(&args, INTERVAL, DEFAULT_INTERVAL)?;
    if interval.is_zero() {
        return Err(usage_error("--interval must be greater than 0"));
    }

    let fallback = explicit
        .as_deref()
        .filter(|value| !value.is_empty())
        .is_none()
        .then(|| local_http::local_management(&app))
        .transpose()?;
    drop(app);
    let addr = local_http::resolve_target(explicit.as_deref(), fallback).await?;

    let started = Instant::now();
    let method = if resume {
        Method::DELETE
    } else if status_only {
        Method::GET
    } else {
        Method::POST
    };
    let (mut snapshot, shutting_down) = if resume && allow_shutting_down {
        fetch_resume_allowing_shutdown(addr, timeout.min(REQUEST_TIMEOUT)).await?
    } else {
        (
            fetch_status(method, addr, timeout.min(REQUEST_TIMEOUT)).await?,
            false,
        )
    };

    if wait && snapshot.in_flight > 0 {
        let deadline = started + timeout;
        loop {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return Err(AppErr::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    format!(
                        "drain did not settle within {}ms ({} in-flight task(s) remaining on {addr})",
                        timeout.as_millis(),
                        snapshot.in_flight
                    ),
                ));
            };
            tokio::time::sleep(interval.min(remaining)).await;
            let req_timeout = deadline
                .saturating_duration_since(Instant::now())
                .max(Duration::from_millis(50))
                .min(REQUEST_TIMEOUT);
            snapshot = fetch_status(Method::GET, addr, req_timeout).await?;
            if snapshot.in_flight == 0 {
                break;
            }
        }
    }

    let settled = snapshot.in_flight == 0;
    let mut record = Record::new()
        .field("addr", addr.to_string())
        .field("draining", snapshot.draining)
        .field("in_flight", snapshot.in_flight as u64)
        .field("settled", settled)
        .field("elapsed_ms", started.elapsed().as_millis() as u64);
    if shutting_down {
        record = record
            .field("shutting_down", true)
            .field("resumed", false);
    }
    Ok(BuiltinOutcome::ok(Output::from(record)))
}

async fn fetch_resume_allowing_shutdown(
    addr: SocketAddr,
    timeout: Duration,
) -> Result<(TaskDrainStatus, bool), AppErr> {
    let reply = local_http::request(Method::DELETE, addr, DRAIN_PATH, timeout, BODY_LIMIT)
        .await
        .map_err(|error| AppErr::new(StatusCode::SERVICE_UNAVAILABLE, error))?;
    if reply.status == StatusCode::CONFLICT {
        let snapshot = serde_json::from_slice(&reply.body).unwrap_or(TaskDrainStatus {
            draining: true,
            in_flight: 0,
        });
        return Ok((snapshot, true));
    }
    parse_status_reply(addr, reply).map(|snapshot| (snapshot, false))
}

async fn fetch_status(
    method: Method,
    addr: SocketAddr,
    timeout: Duration,
) -> Result<TaskDrainStatus, AppErr> {
    let reply = local_http::request(method, addr, DRAIN_PATH, timeout, BODY_LIMIT)
        .await
        .map_err(|error| AppErr::new(StatusCode::SERVICE_UNAVAILABLE, error))?;
    parse_status_reply(addr, reply)
}

fn parse_status_reply(
    addr: SocketAddr,
    reply: local_http::HttpReply,
) -> Result<TaskDrainStatus, AppErr> {
    if reply.status == StatusCode::NOT_FOUND {
        return Err(AppErr::new(
            StatusCode::SERVICE_UNAVAILABLE,
            format!(
                "{DRAIN_PATH} is not served on {addr}; ensure server.management.bind is enabled"
            ),
        ));
    }
    if !reply.status.is_success() {
        return Err(AppErr::new(
            StatusCode::SERVICE_UNAVAILABLE,
            format!(
                "HTTP {}: {}",
                reply.status,
                String::from_utf8_lossy(&reply.body).trim()
            ),
        ));
    }
    serde_json::from_slice(&reply.body).map_err(|error| {
        AppErr::new(
            StatusCode::SERVICE_UNAVAILABLE,
            format!("invalid {DRAIN_PATH} response: {error}"),
        )
    })
}
