//! JSON-RPC 2.0 客户端：复用 `HttpClient`（继承 SSRF 防护、期限传递、链路追踪与 `HttpFake` 测试替身）。

mod batch;
mod error;

pub use batch::{JsonRpcBatchItem, JsonRpcBatchOutcome};
pub use error::JsonRpcClientError;

use super::types::{JsonRpcId, JsonRpcRequest, JsonRpcResponse, JSONRPC_VERSION};
use crate::http_client::{HttpClient, HttpRequest};
use error::from_http_status;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// 复用 `kxed_plugins::http_client::HttpClient` 的 JSON-RPC 2.0 客户端。
#[derive(Clone)]
pub struct JsonRpcClient {
    http: HttpClient,
    endpoint: String,
    headers: Vec<(String, String)>,
    bearer_token: Option<String>,
    timeout: Option<Duration>,
    next_id: Arc<AtomicU64>,
}

impl fmt::Debug for JsonRpcClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JsonRpcClient")
            .field("http", &self.http)
            .field("endpoint", &self.endpoint)
            .field("headers", &self.headers)
            .field(
                "bearer_token",
                &self.bearer_token.as_ref().map(|_| "[redacted]"),
            )
            .field("timeout", &self.timeout)
            .field("next_id", &self.next_id)
            .finish()
    }
}

impl JsonRpcClient {
    /// 基于已有 `HttpClient`（可由 `ctx.http()?` 或 `HttpClient::fake(...)` 取得）构造客户端。
    pub fn new(http: HttpClient, endpoint: impl Into<String>) -> Self {
        Self {
            http,
            endpoint: endpoint.into(),
            headers: Vec::new(),
            bearer_token: None,
            timeout: None,
            next_id: Arc::new(AtomicU64::new(1)),
        }
    }

    /// 附加随每次请求发送的自定义 HTTP 头。
    #[must_use]
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// 设置每次请求携带的 `Authorization: Bearer <token>`。
    #[must_use]
    pub fn with_bearer_token(mut self, token: impl Into<String>) -> Self {
        self.bearer_token = Some(token.into());
        self
    }

    /// 设置单次调用的请求超时上限（仍受 `AppCtx::deadline()` 剩余时间约束）。
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// 开启仅允许公网目标地址的 SSRF 过滤。
    #[must_use]
    pub fn only_public_targets(mut self) -> Self {
        self.http = self.http.only_public_targets();
        self
    }

    /// 发起强类型 JSON-RPC 2.0 调用并解码返回值（自动分配递增数值 `id`）。
    pub async fn call<P: Serialize, R: DeserializeOwned>(
        &self,
        method: &str,
        params: &P,
    ) -> Result<R, JsonRpcClientError> {
        self.call_with_id(self.next_numeric_id(), method, params)
            .await
    }

    /// 使用显式 `JsonRpcId`（字符串幂等号或指定数值）发起强类型 JSON-RPC 2.0 调用并解码返回值。
    pub async fn call_with_id<P: Serialize, R: DeserializeOwned>(
        &self,
        id: impl Into<JsonRpcId>,
        method: &str,
        params: &P,
    ) -> Result<R, JsonRpcClientError> {
        let params =
            serde_json::to_value(params).map_err(|error| JsonRpcClientError::Serialize {
                method: method.to_owned(),
                reason: error.to_string(),
            })?;
        let raw = self.call_raw_with_id(id, method, params).await?;
        serde_json::from_value(raw).map_err(|error| JsonRpcClientError::Deserialize {
            method: method.to_owned(),
            reason: error.to_string(),
        })
    }

    /// 发起原始 JSON 参数调用并返回原始 `result` 值（自动分配递增数值 `id`）。
    pub async fn call_raw(&self, method: &str, params: Value) -> Result<Value, JsonRpcClientError> {
        self.call_raw_with_id(self.next_numeric_id(), method, params)
            .await
    }

    /// 使用显式 `JsonRpcId` 发起原始 JSON 参数调用，严格核对响应 `id`；非 2xx 时保留状态码与结构化错误体。
    pub async fn call_raw_with_id(
        &self,
        id: impl Into<JsonRpcId>,
        method: &str,
        params: Value,
    ) -> Result<Value, JsonRpcClientError> {
        let id = id.into();
        let request = JsonRpcRequest::call(id.clone(), method, normalize_params(params));
        let http_response = self.post(&request).send().await?;
        if !http_response.is_success() {
            return Err(from_http_status(http_response, Some(&id)));
        }
        let response: JsonRpcResponse = http_response.json()?;
        validate_response(&response, Some(&id))?;
        match (response.result, response.error) {
            (Some(value), None) => Ok(value),
            (None, Some(error)) => Err(JsonRpcClientError::Remote(error)),
            _ => Err(JsonRpcClientError::Protocol {
                reason: "response must contain exactly one of result or error".to_owned(),
            }),
        }
    }

    /// 发送不带 `id` 的 Notification，仅校验 HTTP 2xx，不解析响应体。
    pub async fn notify<P: Serialize>(
        &self,
        method: &str,
        params: &P,
    ) -> Result<(), JsonRpcClientError> {
        let params =
            serde_json::to_value(params).map_err(|error| JsonRpcClientError::Serialize {
                method: method.to_owned(),
                reason: error.to_string(),
            })?;
        let request = JsonRpcRequest::notification(method, normalize_params(params));
        let http_response = self.post(&request).send().await?;
        if !http_response.is_success() {
            return Err(from_http_status(http_response, None));
        }
        Ok(())
    }

    pub(super) fn next_numeric_id(&self) -> JsonRpcId {
        JsonRpcId::from_u64(self.next_id.fetch_add(1, Ordering::Relaxed))
    }

    pub(super) fn post<T: Serialize + ?Sized>(&self, payload: &T) -> HttpRequest {
        let mut request = self.http.post(&self.endpoint).json(payload);
        for (name, value) in &self.headers {
            request = request.header(name, value);
        }
        if let Some(token) = &self.bearer_token {
            request = request.with_token(token);
        }
        if let Some(timeout) = self.timeout {
            request = request.timeout(timeout);
        }
        request
    }
}

pub(super) fn normalize_params(params: Value) -> Option<Value> {
    match params {
        Value::Null => None,
        other => Some(other),
    }
}

pub(super) fn validate_response(
    response: &JsonRpcResponse,
    expected_id: Option<&JsonRpcId>,
) -> Result<(), JsonRpcClientError> {
    if response.jsonrpc != JSONRPC_VERSION {
        return Err(JsonRpcClientError::Protocol {
            reason: format!("unsupported jsonrpc version {:?}", response.jsonrpc),
        });
    }
    if let Some(expected) = expected_id {
        if &response.id != expected {
            return Err(JsonRpcClientError::Protocol {
                reason: format!(
                    "response id {:?} did not match request id {:?}",
                    response.id, expected
                ),
            });
        }
    }
    Ok(())
}
