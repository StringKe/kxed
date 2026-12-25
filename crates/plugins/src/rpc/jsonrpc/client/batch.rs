//! JSON-RPC 2.0 客户端批量调用数据结构与乱序对齐逻辑。

use super::error::{JsonRpcClientError, from_http_status};
use super::{JsonRpcClient, normalize_params, validate_response};
use crate::rpc::jsonrpc::types::{JsonRpcError, JsonRpcId, JsonRpcRequest, JsonRpcResponse};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;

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

impl JsonRpcClient {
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
                let id = self.next_numeric_id();
                expected_slots.insert(id.clone(), index);
                wire.push(JsonRpcRequest::call(
                    id,
                    item.method.clone(),
                    item.params.clone(),
                ));
            }
        }
        let http_response = self.post(&wire).send().await?;
        if !http_response.is_success() {
            return Err(from_http_status(http_response, None));
        }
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
}
