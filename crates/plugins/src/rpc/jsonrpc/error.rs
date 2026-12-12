//! `AppErr` 到 JSON-RPC 2.0 错误对象的映射，以及客户端强类型错误定义。

use super::types::{
    JsonRpcError, INTERNAL_ERROR, INVALID_PARAMS, INVALID_REQUEST, METHOD_NOT_FOUND, PARSE_ERROR,
};
use axum::http::HeaderMap;
use kxed_core::{
    resolve_operation_id, AppErr, ErrorFormatCtx, ErrorSurface, SharedErrorFormatter, StatusCode,
};
use serde_json::{Map, Value};

#[cfg(feature = "http-client")]
use crate::http_client::HttpClientError;

/// 将框架 `AppErr` 映射为标准 JSON-RPC 2.0 错误对象：
/// 若已注册 [`SharedErrorFormatter`]，优先使用其 `format_error` 作为 `error.data` 与可选 `jsonrpc_code`；
/// 否则参数解码与校验错误映射到 `-32602`，无业务码的 500 映射到 `-32603`，其余业务错误映射到 `-32000..-32099`。
pub(crate) fn into_jsonrpc_error_with(
    error: &AppErr,
    formatter: Option<&SharedErrorFormatter>,
    headers: Option<&HeaderMap>,
) -> JsonRpcError {
    let mut body = error.body();
    if body.request_id.is_none() {
        body.request_id = kxed_core::audit::current_request_id();
    }
    if let Some(formatter) = formatter {
        let ctx = ErrorFormatCtx {
            surface: ErrorSurface::JsonRpc,
            status: error.status(),
            request_id: body.request_id.as_deref(),
            operation_id: resolve_operation_id(&body, None, None),
            request_headers: headers,
            response_headers: None,
            request_extensions: None,
        };
        if let Some(custom_data) = formatter.format_error(&body, &ctx) {
            let code = formatter
                .jsonrpc_code(&body, &ctx)
                .map(i64::from)
                .unwrap_or_else(|| jsonrpc_code(error.status(), &body.error));
            return JsonRpcError::new(code, body.message).with_data(custom_data);
        }
    }
    let code = jsonrpc_code(error.status(), &body.error);
    let mut data = Map::new();
    data.insert("code".to_owned(), Value::String(body.error));
    data.insert("status".to_owned(), Value::from(body.status));
    data.insert("message".to_owned(), Value::String(body.message.clone()));
    if let Some(secs) = body.retry_after {
        data.insert("retry_after_seconds".to_owned(), Value::from(secs));
    }
    if !body.fields.is_empty() {
        if let Ok(fields) = serde_json::to_value(&body.fields) {
            data.insert("fields".to_owned(), fields);
        }
    }
    if !body.violations.is_empty() {
        if let Ok(violations) = serde_json::to_value(&body.violations) {
            data.insert("violations".to_owned(), violations);
        }
    }
    if !body.details.is_empty() {
        if let Ok(details) = serde_json::to_value(&body.details) {
            data.insert("details".to_owned(), details);
        }
    }
    JsonRpcError::new(code, body.message).with_data(Value::Object(data))
}

pub(crate) fn parse_error(message: &str) -> JsonRpcError {
    JsonRpcError::new(PARSE_ERROR, message)
}

pub(crate) fn invalid_request(message: &str) -> JsonRpcError {
    JsonRpcError::new(INVALID_REQUEST, message)
}

pub(crate) fn method_not_found(method: &str) -> JsonRpcError {
    JsonRpcError::new(METHOD_NOT_FOUND, format!("method `{method}` not found"))
}

pub(crate) fn internal_error(message: &str) -> JsonRpcError {
    JsonRpcError::new(INTERNAL_ERROR, message)
}

fn jsonrpc_code(status: StatusCode, error_code: &str) -> i64 {
    if matches!(error_code, "invalid_json" | "validation_failed") {
        return INVALID_PARAMS;
    }
    if status == StatusCode::INTERNAL_SERVER_ERROR && error_code == "app_error" {
        return INTERNAL_ERROR;
    }
    match status {
        StatusCode::BAD_REQUEST => -32000,
        StatusCode::UNAUTHORIZED => -32001,
        StatusCode::FORBIDDEN => -32003,
        StatusCode::NOT_FOUND => -32004,
        StatusCode::CONFLICT => -32009,
        StatusCode::PRECONDITION_FAILED => -32012,
        StatusCode::PAYLOAD_TOO_LARGE => -32013,
        StatusCode::UNPROCESSABLE_ENTITY => -32022,
        StatusCode::UPGRADE_REQUIRED => -32026,
        StatusCode::TOO_MANY_REQUESTS => -32029,
        StatusCode::BAD_GATEWAY => -32052,
        StatusCode::SERVICE_UNAVAILABLE => -32053,
        StatusCode::GATEWAY_TIMEOUT => -32054,
        status if status.is_client_error() => -32000,
        _ => -32050,
    }
}

/// JSON-RPC 2.0 客户端调用失败：区分传输/超时错误、远端 JSON-RPC 业务错误与编解码协议错误。
#[cfg(feature = "http-client")]
#[non_exhaustive]
#[derive(Debug, thiserror::Error)]
pub enum JsonRpcClientError {
    /// 底层 HTTP 传输、超时、SSRF 拦截或非 2xx 响应失败。
    #[error("JSON-RPC transport failed: {0}")]
    Transport(#[from] HttpClientError),
    /// 远端服务返回了 JSON-RPC 2.0 Error 响应。
    #[error("JSON-RPC remote error {}: {}", .0.code, .0.message)]
    Remote(JsonRpcError),
    /// 请求参数序列化为 JSON 失败。
    #[error("JSON-RPC could not serialize params for `{method}`: {reason}")]
    Serialize { method: String, reason: String },
    /// 响应 `result` 反序列化为目标类型失败。
    #[error("JSON-RPC could not decode result for `{method}`: {reason}")]
    Deserialize { method: String, reason: String },
    /// 远端响应违反 JSON-RPC 2.0 协议（如版本不符、id 不匹配或缺少 result/error）。
    #[error("JSON-RPC protocol error: {reason}")]
    Protocol { reason: String },
}

#[cfg(feature = "http-client")]
impl JsonRpcClientError {
    /// 远端返回的 JSON-RPC 错误对象（若属于远端错误）。
    pub fn remote_error(&self) -> Option<&JsonRpcError> {
        match self {
            Self::Remote(error) => Some(error),
            _ => None,
        }
    }

    /// 底层出站 HTTP 错误（若属于传输错误）。
    pub fn transport_error(&self) -> Option<&HttpClientError> {
        match self {
            Self::Transport(error) => Some(error),
            _ => None,
        }
    }

    /// 是否由远端返回 JSON-RPC 错误引起。
    pub fn is_remote(&self) -> bool {
        matches!(self, Self::Remote(_))
    }

    /// 是否由底层 HTTP 超时或调用方期限耗尽引起。
    pub fn is_timeout(&self) -> bool {
        matches!(
            self,
            Self::Transport(
                HttpClientError::Timeout { .. } | HttpClientError::DeadlineExceeded { .. }
            )
        )
    }
}

#[cfg(feature = "http-client")]
impl From<JsonRpcClientError> for AppErr {
    fn from(error: JsonRpcClientError) -> Self {
        match error {
            JsonRpcClientError::Transport(transport) => transport.into(),
            JsonRpcClientError::Remote(remote) => {
                tracing::warn!(
                    code = remote.code,
                    error = %remote.message,
                    "remote JSON-RPC call returned an error"
                );
                AppErr::new(StatusCode::BAD_GATEWAY, "upstream JSON-RPC call failed")
                    .with_code("rpc_rejected")
            }
            JsonRpcClientError::Serialize { method, reason } => {
                tracing::warn!(method = %method, error = %reason, "JSON-RPC params serialization failed");
                AppErr::internal(format!("jsonrpc serialize `{method}`: {reason}"))
            }
            JsonRpcClientError::Deserialize { method, reason } => {
                tracing::warn!(method = %method, error = %reason, "JSON-RPC result decode failed");
                AppErr::new(
                    StatusCode::BAD_GATEWAY,
                    "upstream JSON-RPC returned an invalid result",
                )
                .with_code("rpc_invalid")
            }
            JsonRpcClientError::Protocol { reason } => {
                tracing::warn!(error = %reason, "JSON-RPC protocol violation");
                AppErr::new(
                    StatusCode::BAD_GATEWAY,
                    "upstream JSON-RPC violated protocol",
                )
                .with_code("rpc_invalid")
            }
        }
    }
}

#[cfg(test)]
mod error_formatter_tests {
    use super::into_jsonrpc_error_with;
    use kxed_core::{
        AppErr, ErrorBody, ErrorFormatCtx, ErrorFormatter, ErrorSurface, SharedErrorFormatter,
        StatusCode,
    };
    use serde_json::{json, Value};

    struct TestFormatter;
    impl ErrorFormatter for TestFormatter {
        fn format_error(&self, body: &ErrorBody, ctx: &ErrorFormatCtx<'_>) -> Option<Value> {
            assert_eq!(ctx.surface, ErrorSurface::JsonRpc);
            Some(json!({
                "class": "permission_denied",
                "reason": body.error,
                "message": body.message,
                "retryable": false,
                "operation_id": ctx.operation_id,
            }))
        }
        fn jsonrpc_code(&self, _body: &ErrorBody, _ctx: &ErrorFormatCtx<'_>) -> Option<i32> {
            Some(-32043)
        }
    }

    #[test]
    fn jsonrpc_uses_shared_error_formatter_for_data_and_code() {
        let err = AppErr::new(StatusCode::FORBIDDEN, "禁止停用超管")
            .with_code("admin_employee_last_super_admin")
            .with_detail("operation_id", "op-77");
        let fmt = SharedErrorFormatter::new(TestFormatter);
        let rpc = into_jsonrpc_error_with(&err, Some(&fmt), None);
        assert_eq!(rpc.code, -32043);
        let data = rpc.data.expect("error.data");
        assert_eq!(data["class"], "permission_denied");
        assert_eq!(data["reason"], "admin_employee_last_super_admin");
        assert_eq!(data["operation_id"], "op-77");
    }
}
