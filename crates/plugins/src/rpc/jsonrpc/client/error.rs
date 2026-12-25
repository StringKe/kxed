//! JSON-RPC 2.0 客户端强类型错误定义，支持非 2xx 结构化错误体与 `platform_code` 透传。

use super::super::types::{JSONRPC_VERSION, JsonRpcError, JsonRpcId, JsonRpcResponse};
use crate::http_client::{HttpClientError, HttpResponse};
use kxed_core::{AppErr, StatusCode};
use serde_json::Value;
use std::time::Duration;

/// JSON-RPC 2.0 客户端调用失败：区分传输/超时错误、非 2xx HTTP 错误、远端 JSON-RPC 业务错误与编解码协议错误。
#[non_exhaustive]
#[derive(Debug, thiserror::Error)]
pub enum JsonRpcClientError {
    /// 底层 HTTP 传输、超时、SSRF 拦截或熔断失败。
    #[error("JSON-RPC transport failed: {0}")]
    Transport(#[from] HttpClientError),
    /// 远端返回非 2xx HTTP 状态码，同时保留原始传输错误、可选 JSON-RPC 错误对象与结构化 JSON 响应体。
    #[error("JSON-RPC HTTP {status}: {transport}")]
    HttpStatus {
        status: StatusCode,
        remote: Option<Box<JsonRpcError>>,
        body: Option<Box<Value>>,
        #[source]
        transport: Box<HttpClientError>,
    },
    /// 远端服务在 HTTP 2xx 响应中返回了 JSON-RPC 2.0 Error 对象。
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

impl JsonRpcClientError {
    /// 远端返回的非 2xx HTTP 状态码（若有）。
    pub fn http_status(&self) -> Option<StatusCode> {
        match self {
            Self::HttpStatus { status, .. } => Some(*status),
            Self::Transport(error) => error.status(),
            _ => None,
        }
    }

    /// 远端返回的 JSON-RPC 错误对象（HTTP 2xx 或非 2xx 携带合法 JSON-RPC 错误信封时均可取得）。
    pub fn remote_error(&self) -> Option<&JsonRpcError> {
        match self {
            Self::Remote(error) => Some(error),
            Self::HttpStatus { remote, .. } => remote.as_deref(),
            _ => None,
        }
    }

    /// 远端返回的结构化 JSON 错误体（非 2xx 为原始 JSON 响应体，2xx JSON-RPC 错误为 `error.data`）。
    pub fn error_body(&self) -> Option<&Value> {
        match self {
            Self::HttpStatus { body, .. } => body.as_deref(),
            Self::Remote(error) => error.data.as_ref(),
            _ => None,
        }
    }

    /// 从结构化错误体或 `error.data` 中提取上游业务/平台错误码 `platform_code`（支持非空字符串与数字）。
    pub fn platform_code(&self) -> Option<String> {
        match self {
            Self::Remote(error) => error.data.as_ref().and_then(extract_platform_code),
            Self::HttpStatus { remote, body, .. } => remote
                .as_deref()
                .and_then(|err| err.data.as_ref())
                .and_then(extract_platform_code)
                .or_else(|| body.as_deref().and_then(extract_platform_code)),
            Self::Transport(HttpClientError::Status { response, .. }) => response
                .json::<Value>()
                .ok()
                .as_ref()
                .and_then(extract_platform_code),
            _ => None,
        }
    }

    /// 上游 `Retry-After` 或熔断器建议的等待时长。
    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::Transport(error) => error.retry_after(),
            Self::HttpStatus { transport, .. } => transport.retry_after(),
            _ => None,
        }
    }

    /// 底层出站 HTTP 错误（传输失败或非 2xx 状态错误时均可取得）。
    pub fn transport_error(&self) -> Option<&HttpClientError> {
        match self {
            Self::Transport(error) => Some(error),
            Self::HttpStatus { transport, .. } => Some(transport),
            _ => None,
        }
    }

    /// 是否携带远端 JSON-RPC 错误对象。
    pub fn is_remote(&self) -> bool {
        matches!(
            self,
            Self::Remote(_)
                | Self::HttpStatus {
                    remote: Some(_),
                    ..
                }
        )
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

impl From<JsonRpcClientError> for AppErr {
    fn from(error: JsonRpcClientError) -> Self {
        match error {
            JsonRpcClientError::Transport(transport) => transport.into(),
            JsonRpcClientError::HttpStatus { transport, .. } => (*transport).into(),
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

/// 将非 2xx HTTP 响应封装为 `HttpStatus`，尽量解析结构化 JSON 与 JSON-RPC 错误对象而不丢弃原状态。
pub(super) fn from_http_status(
    response: HttpResponse,
    expected_id: Option<&JsonRpcId>,
) -> JsonRpcClientError {
    let status = response.status();
    let body = response.json::<Value>().ok();
    let remote = body
        .as_ref()
        .and_then(|value| parse_remote_error(value, expected_id));
    let transport = match response.require_success() {
        Err(error) => error,
        Ok(_) => unreachable!("from_http_status is only called for non-2xx responses"),
    };
    JsonRpcClientError::HttpStatus {
        status,
        remote: remote.map(Box::new),
        body: body.map(Box::new),
        transport: Box::new(transport),
    }
}

pub(super) fn parse_remote_error(
    value: &Value,
    expected_id: Option<&JsonRpcId>,
) -> Option<JsonRpcError> {
    let parsed: JsonRpcResponse = serde_json::from_value(value.clone()).ok()?;
    if parsed.jsonrpc != JSONRPC_VERSION || parsed.result.is_some() {
        return None;
    }
    let error = parsed.error?;
    let id_ok = expected_id
        .is_none_or(|expected| &parsed.id == expected || matches!(parsed.id, JsonRpcId::Null));
    id_ok.then_some(error)
}

fn extract_platform_code(value: &Value) -> Option<String> {
    let object = value.as_object()?;
    if let Some(code) = object.get("platform_code").and_then(value_to_code) {
        return Some(code);
    }
    for nested_key in ["details", "data"] {
        if let Some(code) = object
            .get(nested_key)
            .and_then(Value::as_object)
            .and_then(|nested| nested.get("platform_code"))
            .and_then(value_to_code)
        {
            return Some(code);
        }
    }
    if let Some(err_obj) = object.get("error").and_then(Value::as_object) {
        if let Some(code) = err_obj.get("platform_code").and_then(value_to_code) {
            return Some(code);
        }
        for nested_key in ["data", "details"] {
            if let Some(nested) = err_obj.get(nested_key).and_then(Value::as_object) {
                if let Some(code) = nested.get("platform_code").and_then(value_to_code) {
                    return Some(code);
                }
                if let Some(code) = nested
                    .get("details")
                    .and_then(Value::as_object)
                    .and_then(|details| details.get("platform_code"))
                    .and_then(value_to_code)
                {
                    return Some(code);
                }
            }
        }
    }
    None
}

fn value_to_code(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if !text.trim().is_empty() => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}
