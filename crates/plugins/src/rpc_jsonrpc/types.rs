//! JSON-RPC 2.0 协议类型、标准错误码常量与严格请求帧解析。

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::fmt;
use std::hash::{Hash, Hasher};

/// JSON-RPC 协议版本常量。
pub const JSONRPC_VERSION: &str = "2.0";
/// 服务端默认挂载路径。
pub const DEFAULT_PATH: &str = "/jsonrpc";
/// 批量请求默认最大条目数。
pub const DEFAULT_MAX_BATCH_SIZE: usize = 32;
/// 单次 HTTP 请求体默认字节上限（1 MiB）。
pub const DEFAULT_MAX_BODY_BYTES: usize = 1024 * 1024;

/// JSON 解析失败。
pub const PARSE_ERROR: i64 = -32700;
/// 非法 JSON-RPC 请求结构、空批或超批上限。
pub const INVALID_REQUEST: i64 = -32600;
/// 未知方法或内部隐藏方法。
pub const METHOD_NOT_FOUND: i64 = -32601;
/// 方法参数反序列化失败或校验未通过。
pub const INVALID_PARAMS: i64 = -32602;
/// 服务端内部错误。
pub const INTERNAL_ERROR: i64 = -32603;
/// 服务端保留应用错误码下界。
pub const APP_ERROR_MIN: i64 = -32099;
/// 服务端保留应用错误码上界。
pub const APP_ERROR_MAX: i64 = -32000;

/// JSON-RPC 2.0 请求与响应标识符：支持整数、字符串或 `null`。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum JsonRpcId {
    Integer(i64),
    Unsigned(u64),
    Text(String),
    Null,
}

impl JsonRpcId {
    /// 从 `u64` 构造规范数字标识：落入 `i64` 范围时优先使用 `Integer` 以与 JSON 解码形态一致。
    pub fn from_u64(value: u64) -> Self {
        match i64::try_from(value) {
            Ok(signed) => Self::Integer(signed),
            Err(_) => Self::Unsigned(value),
        }
    }
}

impl PartialEq for JsonRpcId {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Integer(left), Self::Integer(right)) => left == right,
            (Self::Unsigned(left), Self::Unsigned(right)) => left == right,
            (Self::Integer(left), Self::Unsigned(right)) => {
                u64::try_from(*left).is_ok_and(|value| value == *right)
            }
            (Self::Unsigned(left), Self::Integer(right)) => {
                u64::try_from(*right).is_ok_and(|value| *left == value)
            }
            (Self::Text(left), Self::Text(right)) => left == right,
            (Self::Null, Self::Null) => true,
            _ => false,
        }
    }
}

impl Eq for JsonRpcId {}

impl Hash for JsonRpcId {
    fn hash<H: Hasher>(&self, state: &mut H) {
        match self {
            Self::Integer(value) if *value >= 0 => {
                0u8.hash(state);
                (*value as u64).hash(state);
            }
            Self::Unsigned(value) => {
                0u8.hash(state);
                value.hash(state);
            }
            Self::Integer(value) => {
                1u8.hash(state);
                value.hash(state);
            }
            Self::Text(text) => {
                2u8.hash(state);
                text.hash(state);
            }
            Self::Null => 3u8.hash(state),
        }
    }
}

impl From<i64> for JsonRpcId {
    fn from(value: i64) -> Self {
        Self::Integer(value)
    }
}

impl From<u64> for JsonRpcId {
    fn from(value: u64) -> Self {
        Self::from_u64(value)
    }
}

impl From<String> for JsonRpcId {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<&str> for JsonRpcId {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

/// JSON-RPC 2.0 错误对象。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct JsonRpcError {
    pub code: i64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl JsonRpcError {
    /// 构造不带附加 `data` 的 JSON-RPC 错误对象。
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    /// 为错误对象附加结构化 `data`。
    #[must_use]
    pub fn with_data(mut self, data: Value) -> Self {
        self.data = Some(data);
        self
    }
}

impl fmt::Display for JsonRpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "JSON-RPC error {}: {}", self.code, self.message)
    }
}

impl std::error::Error for JsonRpcError {}

/// JSON-RPC 2.0 请求对象；`id` 为 `None` 表示 Notification。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct JsonRpcRequest {
    pub jsonrpc: String,
    pub method: String,
    #[serde(
        default,
        deserialize_with = "deserialize_present_value",
        skip_serializing_if = "Option::is_none"
    )]
    pub params: Option<Value>,
    #[serde(
        default,
        deserialize_with = "deserialize_present_id",
        skip_serializing_if = "Option::is_none"
    )]
    pub id: Option<JsonRpcId>,
}

impl JsonRpcRequest {
    /// 构造需要响应的普通调用请求。
    pub fn call(
        id: impl Into<JsonRpcId>,
        method: impl Into<String>,
        params: Option<Value>,
    ) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_owned(),
            method: method.into(),
            params,
            id: Some(id.into()),
        }
    }

    /// 构造不带 `id` 的 Notification 请求。
    pub fn notification(method: impl Into<String>, params: Option<Value>) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_owned(),
            method: method.into(),
            params,
            id: None,
        }
    }
}

/// JSON-RPC 2.0 响应对象。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct JsonRpcResponse {
    pub jsonrpc: String,
    #[serde(
        default,
        deserialize_with = "deserialize_present_value",
        skip_serializing_if = "Option::is_none"
    )]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcError>,
    pub id: JsonRpcId,
}

fn deserialize_present_value<'de, D>(deserializer: D) -> Result<Option<Value>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Value::deserialize(deserializer).map(Some)
}

fn deserialize_present_id<'de, D>(deserializer: D) -> Result<Option<JsonRpcId>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    JsonRpcId::deserialize(deserializer).map(Some)
}

impl JsonRpcResponse {
    /// 构造成功响应，确保 `result: null` 仍按规范输出。
    pub fn ok(id: JsonRpcId, result: Value) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_owned(),
            result: Some(result),
            error: None,
            id,
        }
    }

    /// 构造失败响应。
    pub fn err(id: JsonRpcId, error: JsonRpcError) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_owned(),
            result: None,
            error: Some(error),
            id,
        }
    }
}

/// 经协议结构校验后的单条调用。
pub(crate) struct ParsedCall {
    pub(crate) id: Option<JsonRpcId>,
    pub(crate) method: String,
    pub(crate) params: Option<Value>,
}

/// 严格校验单条 JSON-RPC 2.0 对象，非法时返回带对应 `id`（可判定时）或 `null` 的 `-32600` 响应。
pub(crate) fn parse_call_object(value: Value) -> Result<ParsedCall, Box<JsonRpcResponse>> {
    let Value::Object(mut object) = value else {
        return Err(invalid_request(
            JsonRpcId::Null,
            "Invalid Request: expected JSON object",
        ));
    };
    let id = match parse_id(&mut object) {
        Ok(id) => id,
        Err(message) => return Err(invalid_request(JsonRpcId::Null, message)),
    };
    let reply_id = id.clone().unwrap_or(JsonRpcId::Null);
    let version = object.get("jsonrpc").and_then(Value::as_str);
    if version != Some(JSONRPC_VERSION) {
        return Err(invalid_request(
            reply_id,
            "Invalid Request: jsonrpc must be \"2.0\"",
        ));
    }
    let Some(Value::String(method)) = object.remove("method") else {
        return Err(invalid_request(
            reply_id,
            "Invalid Request: method must be a string",
        ));
    };
    if method.is_empty() {
        return Err(invalid_request(
            reply_id,
            "Invalid Request: method must not be empty",
        ));
    }
    let params = match object.remove("params") {
        None | Some(Value::Null) => None,
        Some(value @ (Value::Object(_) | Value::Array(_))) => Some(value),
        Some(_) => {
            return Err(invalid_request(
                reply_id,
                "Invalid Request: params must be an object, array or omitted",
            ));
        }
    };
    Ok(ParsedCall { id, method, params })
}

fn parse_id(object: &mut Map<String, Value>) -> Result<Option<JsonRpcId>, &'static str> {
    let Some(raw) = object.remove("id") else {
        return Ok(None);
    };
    match raw {
        Value::Null => Ok(Some(JsonRpcId::Null)),
        Value::String(text) => Ok(Some(JsonRpcId::Text(text))),
        Value::Number(number) => {
            if let Some(signed) = number.as_i64() {
                Ok(Some(JsonRpcId::Integer(signed)))
            } else if let Some(unsigned) = number.as_u64() {
                Ok(Some(JsonRpcId::Unsigned(unsigned)))
            } else {
                Err("Invalid Request: id must not be a fractional number")
            }
        }
        _ => Err("Invalid Request: id must be a string, integer or null"),
    }
}

fn invalid_request(id: JsonRpcId, message: &str) -> Box<JsonRpcResponse> {
    Box::new(JsonRpcResponse::err(
        id,
        JsonRpcError::new(INVALID_REQUEST, message),
    ))
}
