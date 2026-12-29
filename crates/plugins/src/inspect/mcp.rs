//! 运维端口上的 `POST /inspect/mcp`：无会话 Streamable HTTP JSON-RPC 2.0 MCP 服务，供本地编码 AI 代理直接查询最近业务请求、4xx/5xx 报错日志与疑似 N+1 / 慢 SQL 语句形状。

use crate::inspect::http::{InspectHttpState, entry, entry_with_panels, milliseconds};
use crate::inspect::store::{InspectedRequest, InspectedRequests};
use kxed_core::http::StatusCode;
use kxed_core::http::body::to_bytes;
use kxed_core::http::extract::{Request, State};
use kxed_core::http::response::{IntoResponse, Json, Response};
use serde_json::{Value, json};
use std::time::Duration;

pub(crate) const MCP_PATH: &str = "/inspect/mcp";
const PROTOCOL_VERSION: &str = "2025-06-18";
const MAX_BODY_BYTES: usize = 64 * 1024;
const DEFAULT_LIMIT: usize = 20;
const MAX_LIMIT: usize = 200;
const DEFAULT_MIN_REPEATS: u64 = 3;
const DEFAULT_SLOW_SQL_MS: u64 = 50;

pub(crate) async fn handle(State(state): State<InspectHttpState>, request: Request) -> Response {
    let Ok(bytes) = to_bytes(request.into_body(), MAX_BODY_BYTES).await else {
        return reply(Value::Null, Err((-32700, "request body is unreadable")));
    };
    let Ok(message) = serde_json::from_slice::<Value>(&bytes) else {
        return reply(Value::Null, Err((-32700, "invalid JSON")));
    };
    let id = message.get("id").cloned();
    let method = message
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let outcome = match method {
        "initialize" => Ok(initialize()),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(tools()),
        "tools/call" => call(&state, message.get("params")),
        _ if id.is_none() => return StatusCode::ACCEPTED.into_response(),
        _ => Err((-32601, "method not found")),
    };
    match id {
        Some(id) => reply(id, outcome),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

fn reply(id: Value, outcome: Result<Value, (i64, &'static str)>) -> Response {
    let body = match outcome {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => {
            json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
        }
    };
    Json(body).into_response()
}

fn initialize() -> Value {
    json!({
        "protocolVersion": PROTOCOL_VERSION,
        "capabilities": { "tools": {} },
        "serverInfo": { "name": "kxed-inspect", "version": env!("CARGO_PKG_VERSION") },
    })
}

fn tools() -> Value {
    json!({
        "tools": [
            {
                "name": "inspect_requests",
                "description": "Query recent business HTTP requests recorded in memory with latency, sanitized SQL shapes and WARN/ERROR logs.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "route": { "type": "string", "description": "Exact route template, e.g. /api/orders/{id}" },
                        "status": { "type": "string", "description": "Exact status code like 404 or class like 4xx / 5xx" },
                        "request_id": { "type": "string", "description": "Exact x-request-id" },
                        "min_elapsed_ms": { "type": "integer", "minimum": 0 },
                        "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIMIT }
                    },
                    "additionalProperties": false
                }
            },
            {
                "name": "inspect_errors",
                "description": "List recent requests that returned status >= 400 or emitted WARN/ERROR logs.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "route": { "type": "string" },
                        "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIMIT }
                    },
                    "additionalProperties": false
                }
            },
            {
                "name": "inspect_slow_sql",
                "description": "Find recent requests with repeated SQL shapes (potential N+1 queries) or high SQL execution time.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "min_repeats": { "type": "integer", "minimum": 2, "description": "Minimum executions of the same SQL shape in one request (default 3)" },
                        "min_elapsed_ms": { "type": "integer", "minimum": 0, "description": "Minimum total SQL time in milliseconds (default 50)" },
                        "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIMIT }
                    },
                    "additionalProperties": false
                }
            },
            {
                "name": "inspect_panels",
                "description": "List registered inspect panel descriptors and recent panel traces.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "request_id": { "type": "string", "description": "Exact x-request-id" },
                        "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIMIT }
                    },
                    "additionalProperties": false
                }
            }
        ]
    })
}

fn call(state: &InspectHttpState, params: Option<&Value>) -> Result<Value, (i64, &'static str)> {
    let Some(params) = params else {
        return Err((-32602, "tools/call needs params"));
    };
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return Err((-32602, "tools/call needs a name"));
    };
    let args = params.get("arguments").unwrap_or(&Value::Null);
    let result = match name {
        "inspect_requests" => query_requests(state, args),
        "inspect_errors" => query_errors(&state.requests, args),
        "inspect_slow_sql" => query_slow_sql(&state.requests, args),
        "inspect_panels" => query_panels(state, args),
        _ => Err(format!("unknown inspect tool {name:?}")),
    };
    Ok(match result {
        Ok(value) => tool_success(value),
        Err(message) => tool_failure(&message),
    })
}

fn query_panels(state: &InspectHttpState, args: &Value) -> Result<Value, String> {
    let limit = parse_limit(args)?;
    let request_id = args.get("request_id").and_then(Value::as_str);
    let traces = state.panels.list(request_id, limit);
    let traces: Vec<_> = traces.iter().map(std::sync::Arc::as_ref).collect();
    Ok(json!({
        "descriptors": state.trace_registry.panels(),
        "traces": traces,
    }))
}

fn parse_limit(args: &Value) -> Result<usize, String> {
    let Some(raw) = args.get("limit") else {
        return Ok(DEFAULT_LIMIT);
    };
    let limit = raw
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .filter(|limit| (1..=MAX_LIMIT).contains(limit))
        .ok_or_else(|| format!("limit must be an integer between 1 and {MAX_LIMIT}"))?;
    Ok(limit)
}

fn query_requests(state: &InspectHttpState, args: &Value) -> Result<Value, String> {
    let requests = &state.requests;
    let limit = parse_limit(args)?;
    let route = args.get("route").and_then(Value::as_str);
    let request_id = args.get("request_id").and_then(Value::as_str);
    let min_elapsed = match args.get("min_elapsed_ms") {
        None => Duration::ZERO,
        Some(value) => Duration::from_millis(
            value
                .as_u64()
                .ok_or_else(|| "min_elapsed_ms must be a non-negative integer".to_owned())?,
        ),
    };
    let status = match args.get("status").and_then(Value::as_str) {
        None => None,
        Some(text) => Some(crate::inspect::http::parse_status(text)?),
    };
    let selected = requests.select(limit, |req| {
        status.as_ref().is_none_or(|m| m.matches(req.status))
            && route.is_none_or(|r| req.route == r)
            && request_id.is_none_or(|id| req.request_id == id)
            && req.elapsed >= min_elapsed
    });
    Ok(json!({
        "capacity": requests.capacity(),
        "recorded": requests.len(),
        "requests": selected
            .iter()
            .map(|req| {
                let panels = state.panels.find_by_request_id(&req.request_id);
                entry_with_panels(req, panels.as_deref())
            })
            .collect::<Vec<_>>(),
    }))
}

fn query_errors(requests: &InspectedRequests, args: &Value) -> Result<Value, String> {
    let limit = parse_limit(args)?;
    let route = args.get("route").and_then(Value::as_str);
    let selected = requests.select(limit, |req| {
        route.is_none_or(|r| req.route == r)
            && (req.status >= 400 || !req.logs.is_empty() || req.logs_omitted > 0)
    });
    Ok(json!({
        "recorded": requests.len(),
        "errors": selected.iter().map(|req| entry(req)).collect::<Vec<_>>(),
    }))
}

fn query_slow_sql(requests: &InspectedRequests, args: &Value) -> Result<Value, String> {
    let limit = parse_limit(args)?;
    let min_repeats = match args.get("min_repeats") {
        None => DEFAULT_MIN_REPEATS,
        Some(value) => value
            .as_u64()
            .filter(|&n| n >= 2)
            .ok_or_else(|| "min_repeats must be an integer >= 2".to_owned())?,
    };
    let min_sql = match args.get("min_elapsed_ms") {
        None => Duration::from_millis(DEFAULT_SLOW_SQL_MS),
        Some(value) => Duration::from_millis(
            value
                .as_u64()
                .ok_or_else(|| "min_elapsed_ms must be a non-negative integer".to_owned())?,
        ),
    };
    let selected = requests.select(limit, |req: &InspectedRequest| {
        req.statement_elapsed >= min_sql
            || req
                .statements
                .iter()
                .any(|stmt| stmt.count >= min_repeats || stmt.failures > 0)
    });
    let items: Vec<Value> = selected
        .iter()
        .map(|req| {
            let repeated: Vec<Value> = req
                .statements
                .iter()
                .filter(|stmt| stmt.count >= min_repeats || stmt.failures > 0)
                .map(|stmt| {
                    json!({
                        "sql": stmt.sql,
                        "count": stmt.count,
                        "elapsed_ms": milliseconds(stmt.elapsed),
                        "failures": stmt.failures,
                    })
                })
                .collect();
            json!({
                "id": req.id,
                "request_id": req.request_id,
                "method": req.method,
                "route": req.route,
                "status": req.status,
                "statement_count": req.statement_count,
                "statement_elapsed_ms": milliseconds(req.statement_elapsed),
                "flagged_statements": repeated,
            })
        })
        .collect();
    Ok(json!({
        "recorded": requests.len(),
        "flagged_requests": items,
    }))
}

fn tool_success(value: Value) -> Value {
    json!({
        "content": [{ "type": "text", "text": value.to_string() }],
        "structuredContent": value,
        "isError": false,
    })
}

fn tool_failure(text: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": true })
}
