//! `AppErr` 到 JSON-RPC 2.0 错误对象的服务端映射。

use super::types::{
    INTERNAL_ERROR, INVALID_PARAMS, INVALID_REQUEST, JsonRpcError, METHOD_NOT_FOUND, PARSE_ERROR,
};
use axum::http::HeaderMap;
use kxed_core::{
    AppErr, ErrorFormatCtx, ErrorSurface, SharedErrorFormatter, StatusCode, resolve_operation_id,
};
use serde_json::{Map, Value};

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

#[cfg(test)]
mod error_formatter_tests {
    use super::into_jsonrpc_error_with;
    use kxed_core::{
        AppErr, ErrorBody, ErrorFormatCtx, ErrorFormatter, ErrorSurface, SharedErrorFormatter,
        StatusCode,
    };
    use serde_json::{Value, json};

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
