//! 运维端口上的 `GET /inspect/requests`：最近的请求摘要，新的在前，可按路由、状态码、`x-request-id` 与耗时筛选。

use crate::inspect::mcp::{handle as mcp_handle, MCP_PATH};
use crate::inspect::store::{InspectedRequest, InspectedRequests};
use axum::extract::{RawQuery, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

pub(crate) const REQUESTS_PATH: &str = "/inspect/requests";
const DEFAULT_LIMIT: usize = 50;
/// 每条记录至多约 40 KiB，一次响应至多约 8 MiB，与 `inspect.max_entries` 无关。
const MAX_LIMIT: usize = 200;

pub(crate) fn router(requests: Arc<InspectedRequests>) -> Router {
    Router::new()
        .route(REQUESTS_PATH, get(list))
        .route(MCP_PATH, post(mcp_handle))
        .with_state(requests)
}

#[derive(Default)]
struct Selection {
    route: Option<String>,
    status: Option<StatusMatch>,
    request_id: Option<String>,
    min_elapsed: Duration,
    limit: Option<usize>,
}

pub(crate) enum StatusMatch {
    Exact(u16),
    Class(u16),
}

impl StatusMatch {
    pub(crate) fn matches(&self, code: u16) -> bool {
        match *self {
            Self::Exact(expected) => code == expected,
            Self::Class(class) => code / 100 == class,
        }
    }
}

async fn list(
    State(requests): State<Arc<InspectedRequests>>,
    RawQuery(query): RawQuery,
) -> Response {
    let selection = match parse(query.as_deref().unwrap_or_default()) {
        Ok(selection) => selection,
        Err(message) => {
            let body = json!({ "error": "invalid_query", "message": message });
            return (StatusCode::BAD_REQUEST, Json(body)).into_response();
        }
    };
    let limit = selection.limit.unwrap_or(DEFAULT_LIMIT);
    let selected = requests.select(limit, |request| selection.keeps(request));
    let body = json!({
        "capacity": requests.capacity(),
        "recorded": requests.len(),
        "requests": selected.iter().map(|request| entry(request)).collect::<Vec<_>>(),
    });
    Json(body).into_response()
}

fn parse(query: &str) -> Result<Selection, String> {
    let mut selection = Selection::default();
    for (key, value) in form_urlencoded::parse(query.as_bytes()) {
        match key.as_ref() {
            "route" => selection.route = Some(value.into_owned()),
            "request_id" => selection.request_id = Some(value.into_owned()),
            "status" => selection.status = Some(parse_status(&value)?),
            "min_elapsed_ms" => {
                let ms = value.parse::<u64>().map_err(|_| "min_elapsed_ms must be a whole number of milliseconds")?;
                selection.min_elapsed = Duration::from_millis(ms);
            }
            "limit" => {
                let limit = value.parse::<usize>().ok().filter(|limit| (1..=MAX_LIMIT).contains(limit));
                selection.limit = Some(limit.ok_or_else(|| format!("limit must be between 1 and {MAX_LIMIT}"))?);
            }
            other => return Err(format!("unknown parameter {other:?}; use route, status, request_id, min_elapsed_ms or limit")),
        }
    }
    Ok(selection)
}

pub(crate) fn parse_status(value: &str) -> Result<StatusMatch, String> {
    let invalid = || "status must be a status code such as 404 or a class such as 5xx".to_owned();
    if let Some(class) = value.strip_suffix("xx") {
        let class = class
            .parse::<u16>()
            .ok()
            .filter(|class| (1..=5).contains(class));
        return class.map(StatusMatch::Class).ok_or_else(invalid);
    }
    let code = value
        .parse::<u16>()
        .ok()
        .filter(|code| (100..=599).contains(code));
    code.map(StatusMatch::Exact).ok_or_else(invalid)
}

impl Selection {
    fn keeps(&self, request: &InspectedRequest) -> bool {
        let status = self
            .status
            .as_ref()
            .is_none_or(|expected| expected.matches(request.status));
        status
            && self
                .route
                .as_deref()
                .is_none_or(|route| request.route == route)
            && self
                .request_id
                .as_deref()
                .is_none_or(|id| request.request_id == id)
            && request.elapsed >= self.min_elapsed
    }
}

pub(crate) fn entry(request: &InspectedRequest) -> Value {
    let started = request
        .started_at
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let statements: Vec<Value> = request
        .statements
        .iter()
        .map(|statement| {
            json!({
                "sql": statement.sql,
                "count": statement.count,
                "elapsed_ms": milliseconds(statement.elapsed),
                "failures": statement.failures,
            })
        })
        .collect();
    let logs: Vec<Value> = request
        .logs
        .iter()
        .map(|log| json!({ "level": log.level, "target": log.target, "message": log.message }))
        .collect();
    json!({
        "id": request.id,
        "request_id": request.request_id,
        "method": request.method,
        "route": request.route,
        "status": request.status,
        "started_unix_ms": u64::try_from(started.as_millis()).unwrap_or(u64::MAX),
        "elapsed_ms": milliseconds(request.elapsed),
        "statement_count": request.statement_count,
        "statement_elapsed_ms": milliseconds(request.statement_elapsed),
        "statements": statements,
        "logs": logs,
        "logs_omitted": request.logs_omitted,
    })
}

/// 精确到微秒的毫秒数：亚毫秒的语句也有读数。
pub(crate) fn milliseconds(elapsed: Duration) -> f64 {
    (elapsed.as_secs_f64() * 1_000_000.0).round() / 1000.0
}
