//! JSON-RPC 2.0 客户端：复用 `HttpClient`（继承 SSRF 防护、期限传递、链路追踪与 `HttpFake` 测试替身）。

mod batch;
mod error;
mod strict;

pub use batch::{JsonRpcBatchItem, JsonRpcBatchOutcome};
pub use error::JsonRpcClientError;
pub use strict::JsonRpcStrictResponseOptions;

use super::types::{JsonRpcId, JsonRpcRequest, JsonRpcResponse, JSONRPC_VERSION};
use crate::http_client::{HttpClient, HttpRequest, ProtocolRetryPolicy, RedirectPolicy};
use error::from_http_status;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use strict::{parse_strict_non_2xx, parse_strict_success};

/// 复用 `kxed_plugins::http_client::HttpClient` 的 JSON-RPC 2.0 客户端。
#[derive(Clone)]
pub struct JsonRpcClient {
    http: HttpClient,
    endpoint: String,
    headers: Vec<(String, String)>,
    bearer_token: Option<String>,
    timeout: Option<Duration>,
    redirect: Option<RedirectPolicy>,
    no_proxy: bool,
    protocol_retry: ProtocolRetryPolicy,
    strict_response: Option<JsonRpcStrictResponseOptions>,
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
            .field("redirect", &self.redirect)
            .field("no_proxy", &self.no_proxy)
            .field("protocol_retry", &self.protocol_retry)
            .field("strict_response", &self.strict_response)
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
            redirect: None,
            no_proxy: false,
            protocol_retry: ProtocolRetryPolicy::Default,
            strict_response: None,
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

    /// 覆写单次调用的重定向策略（内部服务直连推荐 `RedirectPolicy::None`）。
    #[must_use]
    pub fn with_redirect(mut self, policy: RedirectPolicy) -> Self {
        self.redirect = Some(policy);
        self
    }

    /// 显式忽略系统代理环境变量直连目标地址（默认 `false`）。
    #[must_use]
    pub fn with_no_proxy(mut self, enabled: bool) -> Self {
        self.no_proxy = enabled;
        self
    }

    /// 覆写底层传输协议级重试策略（默认沿用 `HttpClient` 既有行为；需要严格禁止 HTTP/2 拒流重发时设为 [`ProtocolRetryPolicy::Never`]）。
    #[must_use]
    pub fn with_protocol_retry(mut self, policy: ProtocolRetryPolicy) -> Self {
        self.protocol_retry = policy;
        self
    }

    /// 内部服务直连预设：忽略系统代理、禁止重定向并关闭底层 `reqwest` 协议级重试（`ProtocolRetryPolicy::Never`），同时保留既有框架安全与期限检查。
    #[must_use]
    pub fn with_direct_internal_transport(mut self) -> Self {
        self.no_proxy = true;
        self.redirect = Some(RedirectPolicy::None);
        self.protocol_retry = ProtocolRetryPolicy::Never;
        self
    }

    /// 按需启用客户端严格响应校验（限制 HTTP 200、精确核对 id/envelope、拒绝多余/重复字段与 result/error 并存）。
    #[must_use]
    pub fn with_strict_response(mut self, options: JsonRpcStrictResponseOptions) -> Self {
        self.strict_response = Some(options);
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
        if let Some(strict) = &self.strict_response {
            if !http_response.is_success() {
                return Err(parse_strict_non_2xx(http_response, &id, strict));
            }
            return parse_strict_success(&http_response, &id, strict);
        }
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
        if let Some(policy) = self.redirect {
            request = request.redirect(policy);
        }
        if self.no_proxy {
            request = request.no_proxy();
        }
        if self.protocol_retry != ProtocolRetryPolicy::Default {
            request = request.protocol_retry(self.protocol_retry);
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

#[cfg(all(test, feature = "testing"))]
mod tests {
    use super::{JsonRpcClient, JsonRpcClientError, JsonRpcId};
    use crate::http_client::{FakeResponse, HttpClient, HttpFake, Method};
    use serde_json::{json, Value};

    #[tokio::test]
    async fn strict_errors_belong_only_to_the_corresponding_request() {
        let ids = [
            JsonRpcId::Null,
            JsonRpcId::Unsigned(1),
            JsonRpcId::from("1"),
            JsonRpcId::from("订单"),
            JsonRpcId::Integer(i64::MIN),
            JsonRpcId::Unsigned(u64::MAX),
        ];
        let endpoint = "https://rpc.example.test/orders";
        for status in [200, 201, 400, 503] {
            for id in &ids {
                for reply in &ids {
                    let body = json!({
                        "jsonrpc": "2.0", "id": reply,
                        "error": {"code": -32001, "message": "缺货", "data": {"sku": 123}}
                    });
                    let sent = json!(id);
                    let response = FakeResponse::json(&body).with_status(status);
                    let fake = HttpFake::new().route(Method::POST, endpoint, move |request| {
                        let payload: Value = request.json().unwrap();
                        assert_eq!(payload.get("id"), Some(&sent));
                        response.clone()
                    });
                    let client = JsonRpcClient::new(HttpClient::fake(&fake), endpoint)
                        .with_strict_response(Default::default());
                    let error = client
                        .call_raw_with_id(id.clone(), "orders.new", json!({}))
                        .await
                        .unwrap_err();
                    fake.assert_sent_count(1);
                    if json!(id) != body["id"] || status == 201 {
                        assert!(
                            matches!(error, JsonRpcClientError::Protocol { .. }),
                            "{status}: {id:?} → {reply:?}, {error:?}"
                        );
                        continue;
                    }
                    let remote = error.remote_error().unwrap();
                    assert_eq!(remote.code, -32001);
                    assert_eq!(remote.message, "缺货");
                    assert_eq!(remote.data, Some(json!({"sku": 123})));
                    if status == 200 {
                        assert!(matches!(error, JsonRpcClientError::Remote(_)));
                    } else {
                        assert_eq!(error.http_status().unwrap().as_u16(), status);
                        assert_eq!(error.error_body(), Some(&body));
                    }
                }
            }
        }
    }
}
