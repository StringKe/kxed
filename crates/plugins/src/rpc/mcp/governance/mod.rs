//! MCP 后台治理模式执行器：`search_tools` 权限感知检索与 `execute_tools` 统一受控执行。

mod config;
mod execute;
mod search;

pub use config::{
    McpGovernanceConfig, DEFAULT_MAX_EXECUTE_CALLS, DEFAULT_MAX_SEARCH_LIMIT, DEFAULT_SEARCH_LIMIT,
};
pub(crate) use execute::execute_tools;
pub(crate) use search::search_tools;

use axum::http::StatusCode;
use axum::response::Response;
use kxed_core::AppErr;
use serde_json::{json, Map, Value};

/// 治理模式工具发现元工具名。
pub const SEARCH_TOOLS_NAME: &str = "search_tools";
/// 治理模式工具执行元工具名。
pub const EXECUTE_TOOLS_NAME: &str = "execute_tools";

const VERSION_CONFLICT_CODE: &str = "database_version_conflict";

pub(crate) enum GovernanceOutcome {
    Tool { payload: Value, is_error: bool },
    Http(Response),
}

pub(crate) fn format_app_error(error: &AppErr, expected_version: Option<i64>) -> Value {
    let body = error.body();
    let is_version_conflict = body.error == VERSION_CONFLICT_CODE
        || body.error.ends_with("_version_conflict")
        || (body.status == StatusCode::CONFLICT.as_u16() && expected_version.is_some());
    let mut map = Map::new();
    map.insert("code".to_owned(), Value::String(body.error));
    map.insert("status".to_owned(), Value::from(body.status));
    map.insert("message".to_owned(), Value::String(body.message));
    if let Some(secs) = body.retry_after {
        map.insert("retry_after".to_owned(), Value::from(secs));
        map.insert("retry_after_seconds".to_owned(), Value::from(secs));
    }
    if !body.fields.is_empty() {
        if let Ok(fields) = serde_json::to_value(&body.fields) {
            map.insert("fields".to_owned(), fields);
        }
    }
    if !body.violations.is_empty() {
        if let Ok(violations) = serde_json::to_value(&body.violations) {
            map.insert("violations".to_owned(), violations);
        }
    }
    if !body.details.is_empty() {
        if let Ok(details) = serde_json::to_value(&body.details) {
            map.insert("details".to_owned(), details);
        }
    }
    if is_version_conflict {
        map.insert("conflict".to_owned(), Value::Bool(true));
        map.insert("retryable".to_owned(), Value::Bool(true));
        if let Some(version) = expected_version {
            map.insert("expected_version".to_owned(), Value::from(version));
        }
        map.insert(
            "hint".to_owned(),
            Value::String(
                "optimistic lock version conflict: re-read the latest resource version and retry with the updated expected_version"
                    .to_owned(),
            ),
        );
    }
    Value::Object(map)
}

pub(super) fn invalid_arguments(message: &str) -> GovernanceOutcome {
    GovernanceOutcome::Tool {
        payload: json!({
            "error": {
                "code": "invalid_json",
                "status": 400,
                "message": message,
            }
        }),
        is_error: true,
    }
}
