//! JSON-RPC 2.0 客户端：复用 `HttpClient`（继承 SSRF 防护、期限传递、链路追踪与 `HttpFake` 测试替身）。

use super::error::JsonRpcClientError;
use super::types::{JsonRpcError, JsonRpcId, JsonRpcRequest, JsonRpcResponse, JSONRPC_VERSION};
use crate::http_client::{HttpClient, HttpRequest};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// 批量 JSON-RPC 调用中的单条请求项。
#[derive(Clone, Debug, PartialEq)]
pub struct JsonRpcBatchItem {
    method: String,
    params: Option<Value>,
    notify: bool,
}

impl JsonRpcBatchItem {
    /// 构造带原始 JSON 参数的普通请求项。
    pub fn call(method: impl Into<String>, params: Value) -> Self {
        Self {
            method: method.into(),
            params: normalize_params(params),
            notify: false,
        }
    }

    /// 构造带强类型参数的普通请求项。
    pub fn call_typed<P: Serialize>(
        method: impl Into<String>,
        params: &P,
    ) -> Result<Self, JsonRpcClientError> {
        let method = method.into();
        let value =
            serde_json::to_value(params).map_err(|error| JsonRpcClientError::Serialize {
                method: method.clone(),
                reason: error.to_string(),
            })?;
        Ok(Self {
            method,
            params: normalize_params(value),
            notify: false,
        })
    }

    /// 构造不期待响应的 Notification 项。
    pub fn notification(method: impl Into<String>, params: Value) -> Self {
        Self {
            method: method.into(),
            params: normalize_params(params),
            notify: true,
        }
    }
}

/// 批量调用中按原请求顺序对齐的单条结果。
#[derive(Clone, Debug, PartialEq)]
pub enum JsonRpcBatchOutcome {
    /// 远端返回了成功结果。
    Result(Value),
    /// 远端返回了 JSON-RPC 业务/协议错误。
    Error(JsonRpcError),
    /// 该项为 Notification，按协议无响应。
    Notified,
}

impl JsonRpcBatchOutcome {
    /// 转换为 `Result<Option<Value>, JsonRpcError>`：`Notified` 对应 `Ok(None)`。
    pub fn into_result(self) -> Result<Option<Value>, JsonRpcError> {
        match self {
            Self::Result(value) => Ok(Some(value)),
            Self::Error(error) => Err(error),
            Self::Notified => Ok(None),
        }
    }
}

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

    /// 发起强类型 JSON-RPC 2.0 调用并解码返回值。
    pub async fn call<P: Serialize, R: DeserializeOwned>(
        &self,
        method: &str,
        params: &P,
    ) -> Result<R, JsonRpcClientError> {
        let params =
            serde_json::to_value(params).map_err(|error| JsonRpcClientError::Serialize {
                method: method.to_owned(),
                reason: error.to_string(),
            })?;
        let raw = self.call_raw(method, params).await?;
        serde_json::from_value(raw).map_err(|error| JsonRpcClientError::Deserialize {
            method: method.to_owned(),
            reason: error.to_string(),
        })
    }

    /// 发起原始 JSON 参数调用并返回原始 `result` 值。
    pub async fn call_raw(&self, method: &str, params: Value) -> Result<Value, JsonRpcClientError> {
        let id = JsonRpcId::from_u64(self.next_id.fetch_add(1, Ordering::Relaxed));
        let request = JsonRpcRequest::call(id.clone(), method, normalize_params(params));
        let response: JsonRpcResponse = self.post(&request).receive_json().await?;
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
        self.post(&request).send().await?.error_for_status()?;
        Ok(())
    }

    /// 发送批量请求，并按原请求顺序对齐返回每条结果（即使远端乱序响应）。
    pub async fn batch(
        &self,
        items: &[JsonRpcBatchItem],
    ) -> Result<Vec<JsonRpcBatchOutcome>, JsonRpcClientError> {
        if items.is_empty() {
            return Ok(Vec::new());
        }
        let mut wire = Vec::with_capacity(items.len());
        let mut expected_slots: HashMap<JsonRpcId, usize> = HashMap::new();
        for (index, item) in items.iter().enumerate() {
            if item.notify {
                wire.push(JsonRpcRequest::notification(
                    item.method.clone(),
                    item.params.clone(),
                ));
            } else {
                let id = JsonRpcId::from_u64(self.next_id.fetch_add(1, Ordering::Relaxed));
                expected_slots.insert(id.clone(), index);
                wire.push(JsonRpcRequest::call(
                    id,
                    item.method.clone(),
                    item.params.clone(),
                ));
            }
        }
        let http_response = self.post(&wire).send().await?.error_for_status()?;
        if expected_slots.is_empty() {
            return Ok(vec![JsonRpcBatchOutcome::Notified; items.len()]);
        }
        let payload: Value = http_response.json()?;
        // 批量本身被服务端拒绝时（如超批上限 -32600）按规范返回单个错误对象。
        if payload.is_object() {
            let single: JsonRpcResponse =
                serde_json::from_value(payload).map_err(|error| JsonRpcClientError::Protocol {
                    reason: format!("invalid JSON-RPC error object for batch: {error}"),
                })?;
            if let Some(error) = single.error {
                return Err(JsonRpcClientError::Remote(error));
            }
            return Err(JsonRpcClientError::Protocol {
                reason: "expected batch response array from server".to_owned(),
            });
        }
        let entries: Vec<JsonRpcResponse> =
            serde_json::from_value(payload).map_err(|error| JsonRpcClientError::Protocol {
                reason: format!("invalid batch response array: {error}"),
            })?;
        let mut outcomes: Vec<Option<JsonRpcBatchOutcome>> = items
            .iter()
            .map(|item| item.notify.then_some(JsonRpcBatchOutcome::Notified))
            .collect();
        for entry in entries {
            validate_response(&entry, None)?;
            let Some(slot) = expected_slots.remove(&entry.id) else {
                return Err(JsonRpcClientError::Protocol {
                    reason: format!("unexpected or duplicate batch response id {:?}", entry.id),
                });
            };
            let outcome = match (entry.result, entry.error) {
                (Some(value), None) => JsonRpcBatchOutcome::Result(value),
                (None, Some(error)) => JsonRpcBatchOutcome::Error(error),
                _ => {
                    return Err(JsonRpcClientError::Protocol {
                        reason: "batch entry must contain exactly one of result or error"
                            .to_owned(),
                    });
                }
            };
            outcomes[slot] = Some(outcome);
        }
        if !expected_slots.is_empty() {
            return Err(JsonRpcClientError::Protocol {
                reason: format!(
                    "missing {} response(s) in JSON-RPC batch reply",
                    expected_slots.len()
                ),
            });
        }
        Ok(outcomes
            .into_iter()
            .map(|slot| slot.unwrap_or(JsonRpcBatchOutcome::Notified))
            .collect())
    }

    fn post<T: Serialize + ?Sized>(&self, payload: &T) -> HttpRequest {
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

fn normalize_params(params: Value) -> Option<Value> {
    match params {
        Value::Null => None,
        other => Some(other),
    }
}

fn validate_response(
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

#[cfg(test)]
mod tests {
    use super::JsonRpcClient;
    use crate::http_client::{HttpClient, HttpClientConfig};

    #[test]
    fn debug_redacts_bearer_token() {
        let token = "tok_live_super_secret_rpc_token";
        let http = HttpClient::new(&HttpClientConfig::default()).expect("http client");
        let client = JsonRpcClient::new(http, "https://rpc.example").with_bearer_token(token);
        let debug = format!("{client:?}");
        assert!(!debug.contains(token), "{debug}");
        assert!(debug.contains("[redacted]"), "{debug}");
    }
}
