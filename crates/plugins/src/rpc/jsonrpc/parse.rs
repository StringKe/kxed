//! JSON-RPC 2.0 请求帧严格解析：支持拒绝任意层级重复 JSON 字段、未知顶层字段与 `id` 严格约束。

use super::strict::JsonRpcStrictSingleOptions;
use super::types::{
    JsonRpcError, JsonRpcId, JsonRpcResponse, ParsedCall, INVALID_REQUEST, JSONRPC_VERSION,
};
use serde::de::{DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};
use std::fmt;

pub(crate) enum StrictJsonError {
    Syntax,
    DuplicateKey(String),
}

/// 递归解析 JSON 并拒绝任意对象层级的重复字段，同时拒绝尾随非空白字符。
pub(crate) fn parse_json_rejecting_duplicates(bytes: &[u8]) -> Result<Value, StrictJsonError> {
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    let mut duplicate = None;
    let value = UniqueValueSeed {
        duplicate: &mut duplicate,
    }
    .deserialize(&mut deserializer)
    .map_err(|_| match duplicate.take() {
        Some(key) => StrictJsonError::DuplicateKey(key),
        None => StrictJsonError::Syntax,
    })?;
    deserializer.end().map_err(|_| StrictJsonError::Syntax)?;
    Ok(value)
}

/// 严格校验单条 JSON-RPC 2.0 对象，非法时返回带对应 `id`（可判定时）或 `null` 的 `-32600` 响应。
pub(crate) fn parse_call_object(
    value: Value,
    strict: Option<&JsonRpcStrictSingleOptions>,
) -> Result<ParsedCall, Box<JsonRpcResponse>> {
    let Value::Object(mut object) = value else {
        return Err(invalid_request_box(
            JsonRpcId::Null,
            "Invalid Request: expected JSON object",
        ));
    };
    let id = match parse_id(&mut object) {
        Ok(id) => id,
        Err(message) => return Err(invalid_request_box(JsonRpcId::Null, message)),
    };
    if let Some(strict) = strict {
        if let Err(message) = validate_strict_id(id.as_ref(), strict) {
            return Err(invalid_request_box(JsonRpcId::Null, message));
        }
    }
    let reply_id = id.clone().unwrap_or(JsonRpcId::Null);
    let version = object.remove("jsonrpc");
    if version.as_ref().and_then(Value::as_str) != Some(JSONRPC_VERSION) {
        return Err(invalid_request_box(
            reply_id,
            "Invalid Request: jsonrpc must be \"2.0\"",
        ));
    }
    let Some(Value::String(method)) = object.remove("method") else {
        return Err(invalid_request_box(
            reply_id,
            "Invalid Request: method must be a string",
        ));
    };
    if method.is_empty() {
        return Err(invalid_request_box(
            reply_id,
            "Invalid Request: method must not be empty",
        ));
    }
    let params = match object.remove("params") {
        None => None,
        Some(value @ (Value::Null | Value::Object(_) | Value::Array(_))) => Some(value),
        Some(_) => {
            return Err(invalid_request_box(
                reply_id,
                "Invalid Request: params must be an object, array or omitted",
            ));
        }
    };
    if strict.is_some_and(JsonRpcStrictSingleOptions::should_reject_unknown_fields) {
        if let Some((unknown, _)) = object.into_iter().next() {
            return Err(invalid_request_box(
                reply_id,
                &format!("Invalid Request: unknown field `{unknown}`"),
            ));
        }
    }
    Ok(ParsedCall { id, method, params })
}

fn validate_strict_id(
    id: Option<&JsonRpcId>,
    strict: &JsonRpcStrictSingleOptions,
) -> Result<(), &'static str> {
    if strict.is_non_empty_string_id_required() {
        match id {
            Some(JsonRpcId::Text(text)) if !text.trim().is_empty() => {}
            _ => return Err("Invalid Request: id must be a non-empty string"),
        }
    }
    if let Some(limit) = strict.max_id_bytes() {
        if let Some(JsonRpcId::Text(text)) = id {
            if text.len() > limit {
                return Err("Invalid Request: id exceeds max length");
            }
        }
    }
    Ok(())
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

fn invalid_request_box(id: JsonRpcId, message: &str) -> Box<JsonRpcResponse> {
    Box::new(JsonRpcResponse::err(
        id,
        JsonRpcError::new(INVALID_REQUEST, message),
    ))
}

struct UniqueValueSeed<'a> {
    duplicate: &'a mut Option<String>,
}

impl<'de> DeserializeSeed<'de> for UniqueValueSeed<'_> {
    type Value = Value;

    fn deserialize<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        deserializer.deserialize_any(UniqueValueVisitor {
            duplicate: self.duplicate,
        })
    }
}

struct UniqueValueVisitor<'a> {
    duplicate: &'a mut Option<String>,
}

impl<'de> Visitor<'de> for UniqueValueVisitor<'_> {
    type Value = Value;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("any valid JSON value without duplicate object keys")
    }

    fn visit_bool<E>(self, value: bool) -> Result<Value, E> {
        Ok(Value::Bool(value))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Value, E> {
        Ok(Value::Number(value.into()))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Value, E> {
        Ok(Value::Number(value.into()))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Value, E> {
        Ok(Number::from_f64(value).map_or(Value::Null, Value::Number))
    }

    fn visit_str<E>(self, value: &str) -> Result<Value, E> {
        Ok(Value::String(value.to_owned()))
    }

    fn visit_string<E>(self, value: String) -> Result<Value, E> {
        Ok(Value::String(value))
    }

    fn visit_none<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_seq<A>(self, mut seq: A) -> Result<Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        let mut items = Vec::new();
        while let Some(elem) = seq.next_element_seed(UniqueValueSeed {
            duplicate: self.duplicate,
        })? {
            items.push(elem);
        }
        Ok(Value::Array(items))
    }

    fn visit_map<A>(self, mut map: A) -> Result<Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        let mut entries = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if entries.contains_key(&key) {
                *self.duplicate = Some(key.clone());
                return Err(serde::de::Error::custom(format!("duplicate field `{key}`")));
            }
            let value = map.next_value_seed(UniqueValueSeed {
                duplicate: self.duplicate,
            })?;
            entries.insert(key, value);
        }
        Ok(Value::Object(entries))
    }
}

pub(crate) fn parse_body(
    state: &super::plugin::JsonRpcState,
    bytes: &[u8],
) -> Result<
    serde_json::Value,
    (
        super::strict::JsonRpcProtocolErrorKind,
        super::types::JsonRpcError,
    ),
> {
    let reject_duplicates = state
        .strict_single
        .as_ref()
        .is_some_and(super::strict::JsonRpcStrictSingleOptions::should_reject_duplicate_fields);
    if reject_duplicates {
        parse_json_rejecting_duplicates(bytes).map_err(|error| match error {
            StrictJsonError::DuplicateKey(key) => (
                super::strict::JsonRpcProtocolErrorKind::InvalidRequest,
                super::error::invalid_request(&format!("Invalid Request: duplicate field `{key}`")),
            ),
            StrictJsonError::Syntax => (
                super::strict::JsonRpcProtocolErrorKind::ParseError,
                super::error::parse_error("Parse error: invalid JSON"),
            ),
        })
    } else {
        serde_json::from_slice::<serde_json::Value>(bytes).map_err(|_| {
            (
                super::strict::JsonRpcProtocolErrorKind::ParseError,
                super::error::parse_error("Parse error: invalid JSON"),
            )
        })
    }
}

pub(crate) fn is_length_limit_error(error: &axum::Error) -> bool {
    let mut current: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(err) = current {
        if err.to_string().contains("length limit exceeded") {
            return true;
        }
        current = err.source();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::parse_call_object;
    use serde_json::{json, Value};

    #[test]
    fn params_presence_and_error_ids_are_independent() {
        let cases = [
            (None, true),
            (Some(Value::Null), true),
            (Some(json!({})), true),
            (Some(json!([])), true),
            (Some(json!({"id": null, "items": [0, false]})), true),
            (Some(json!([null, {"x": 1}])), true),
            (Some(json!(0)), false),
            (Some(json!(false)), false),
            (Some(json!("null")), false),
        ];
        for id in [
            None,
            Some(Value::Null),
            Some(json!("订单")),
            Some(json!(i64::MIN)),
            Some(json!(u64::MAX)),
        ] {
            for (params, valid) in &cases {
                let mut request = json!({"jsonrpc": "2.0", "method": "orders.list"});
                if let Some(id) = &id {
                    request["id"] = id.clone();
                }
                if let Some(params) = params {
                    request["params"] = params.clone();
                }
                let result = parse_call_object(request, None);
                if *valid {
                    let call = result.unwrap();
                    assert_eq!(&call.params, params, "id={id:?}");
                    assert_eq!(call.id.map(|value| json!(value)), id);
                } else {
                    let Err(response) = result else {
                        panic!("非法入参被接受 {params:?}")
                    };
                    assert_eq!(response.error.unwrap().code, -32600);
                    assert_eq!(json!(response.id), id.clone().unwrap_or(Value::Null));
                }
            }
        }
    }
}
