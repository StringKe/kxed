//! MCP 统一脱敏调用/拒绝事件钩子与 RFC 9728 401 `WWW-Authenticate` 响应头辅助。

use axum::http::header::WWW_AUTHENTICATE;
use axum::http::{HeaderValue, StatusCode};
use axum::response::Response;
use kxed_core::plugin::{PluginError, PluginResult};
use std::sync::Arc;

/// MCP 调用或鉴权裁决结果分类（脱敏摘要）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum McpAuditOutcome {
    /// 调用已通过认证与授权并成功返回。
    Allowed,
    /// 缺失、无效、过期或已撤销凭据，返回 401。
    Unauthenticated,
    /// 凭据有效但 scope 或策略拒绝，返回 403。
    Forbidden,
    /// 认证或授权依赖不可用（fail-closed），返回 503。
    Unavailable,
    /// 参数、超时、响应超限或业务执行错误。
    Error,
}

/// MCP 脱敏事件载荷（严禁携带 Bearer 令牌、Cookie 或原始入参正文）。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct McpEvent {
    pub mode: &'static str,
    pub method: String,
    pub tool_name: Option<String>,
    pub subject: Option<String>,
    pub tenant: Option<String>,
    pub credential_id: Option<String>,
    pub request_id: Option<String>,
    pub outcome: McpAuditOutcome,
    pub error_code: Option<String>,
}

/// MCP 调用与拒绝事件发射钩子：可供宿主桥接至 `EventEmitter`、审计表或监控指标。
pub trait McpEventHook: Send + Sync + 'static {
    fn on_event(&self, event: McpEvent);
}

impl<F> McpEventHook for F
where
    F: Fn(McpEvent) + Send + Sync + 'static,
{
    fn on_event(&self, event: McpEvent) {
        self(event);
    }
}

pub(crate) type SharedMcpEventHook = Arc<dyn McpEventHook>;

pub(crate) fn emit_mcp_event(hook: Option<&SharedMcpEventHook>, event: McpEvent) {
    if let Some(hook) = hook {
        hook.on_event(event);
    }
}

pub(crate) fn validate_resource_metadata_url(url: &str) -> PluginResult {
    let trimmed = url.trim();
    if trimmed.is_empty()
        || !trimmed
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && byte != b'"' && byte != b'\\')
    {
        return Err(PluginError::config(
            "mcp resource_metadata_url must be a non-empty printable ASCII URL without quotes or backslashes",
        ));
    }
    Ok(())
}

/// 若响应为 HTTP 401 且配置了 RFC 9728 `resource_metadata_url`，自动写入标准 `WWW-Authenticate` Bearer 挑战头。
pub(crate) fn attach_resource_metadata_header(
    response: &mut Response,
    resource_metadata_url: Option<&str>,
) {
    if response.status() != StatusCode::UNAUTHORIZED {
        return;
    }
    let Some(url) = resource_metadata_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return;
    };
    let sanitized: String = url
        .chars()
        .filter(|ch| ch.is_ascii_graphic())
        .map(|ch| match ch {
            '"' | '\\' => '\'',
            other => other,
        })
        .collect();
    let header_value = format!("Bearer error=\"invalid_token\", resource_metadata=\"{sanitized}\"");
    if let Ok(value) = HeaderValue::from_str(&header_value) {
        response.headers_mut().insert(WWW_AUTHENTICATE, value);
    }
}

pub(crate) fn outcome_of_app_err(error: &kxed_core::AppErr) -> McpAuditOutcome {
    match error.status() {
        StatusCode::UNAUTHORIZED => McpAuditOutcome::Unauthenticated,
        StatusCode::FORBIDDEN => McpAuditOutcome::Forbidden,
        StatusCode::SERVICE_UNAVAILABLE => McpAuditOutcome::Unavailable,
        _ => McpAuditOutcome::Error,
    }
}

pub(crate) fn classify_tool_value(value: &serde_json::Value) -> (McpAuditOutcome, Option<String>) {
    if value.get("isError").and_then(serde_json::Value::as_bool) != Some(true) {
        return (McpAuditOutcome::Allowed, None);
    }
    let err_obj = value.get("structuredContent").and_then(|v| v.get("error"));
    let status = err_obj
        .and_then(|e| e.get("status"))
        .and_then(serde_json::Value::as_u64);
    let code = err_obj
        .and_then(|e| e.get("code").or_else(|| e.get("error")))
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    let kind = match status {
        Some(401) => McpAuditOutcome::Unauthenticated,
        Some(403) => McpAuditOutcome::Forbidden,
        Some(503) => McpAuditOutcome::Unavailable,
        _ => McpAuditOutcome::Error,
    };
    (kind, code)
}

pub(crate) fn classify_http_status(status: StatusCode) -> (McpAuditOutcome, Option<String>) {
    match status {
        StatusCode::UNAUTHORIZED => (
            McpAuditOutcome::Unauthenticated,
            Some("unauthenticated".to_owned()),
        ),
        StatusCode::FORBIDDEN => (McpAuditOutcome::Forbidden, Some("forbidden".to_owned())),
        StatusCode::SERVICE_UNAVAILABLE => (
            McpAuditOutcome::Unavailable,
            Some("authentication_unavailable".to_owned()),
        ),
        _ => (McpAuditOutcome::Error, None),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_call_event(
    hook: Option<&SharedMcpEventHook>,
    mode: &'static str,
    tool_name: &str,
    subject: Option<String>,
    tenant: Option<String>,
    request_id: Option<String>,
    outcome: McpAuditOutcome,
    error_code: Option<String>,
) {
    emit_mcp_event(
        hook,
        McpEvent {
            mode,
            method: "tools/call".to_owned(),
            tool_name: Some(tool_name.to_owned()),
            subject,
            tenant,
            credential_id: None,
            request_id,
            outcome,
            error_code,
        },
    );
}

pub(crate) fn tool_success(value: serde_json::Value) -> serde_json::Value {
    tool_structured(value, false)
}

pub(crate) fn tool_structured(value: serde_json::Value, is_error: bool) -> serde_json::Value {
    serde_json::json!({
        "content": [{ "type": "text", "text": value.to_string() }],
        "structuredContent": value,
        "isError": is_error,
    })
}

pub(crate) fn tool_app_error_with(
    error: &kxed_core::AppErr,
    formatter: Option<&kxed_core::SharedErrorFormatter>,
    headers: Option<&axum::http::HeaderMap>,
    extensions: Option<&axum::http::Extensions>,
) -> serde_json::Value {
    let text = error.to_string();
    let structured = formatter
        .and_then(|fmt| {
            let mut body = error.body();
            if body.request_id.is_none() {
                body.request_id = kxed_core::audit::current_request_id();
            }
            let ctx = kxed_core::ErrorFormatCtx {
                surface: kxed_core::ErrorSurface::Mcp,
                status: error.status(),
                request_id: body.request_id.as_deref(),
                operation_id: kxed_core::resolve_operation_id(&body, extensions, None),
                request_headers: headers,
                response_headers: None,
                request_extensions: extensions,
            };
            fmt.format_error(&body, &ctx)
        })
        .unwrap_or_else(|| super::governance::format_app_error(error, None));
    serde_json::json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": { "error": structured },
        "isError": true,
    })
}

pub(crate) fn tool_failure(text: &str) -> serde_json::Value {
    serde_json::json!({ "content": [{ "type": "text", "text": text }], "isError": true })
}
