//! JSON-RPC 2.0 客户端严格响应校验选项与响应帧校验逻辑。

use super::super::parse::{parse_json_rejecting_duplicates, StrictJsonError};
use super::super::types::{JsonRpcError, JsonRpcId, JSONRPC_VERSION};
use super::error::JsonRpcClientError;
use crate::http_client::HttpResponse;
use kxed_core::StatusCode;
use serde_json::{Map, Value};

/// JSON-RPC 2.0 客户端严格响应校验选项：按需启用，默认客户端行为保持宽松兼容。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JsonRpcStrictResponseOptions {
    require_http_200: bool,
    reject_unknown_fields: bool,
    reject_duplicate_fields: bool,
    strict_error_envelope: bool,
}

impl Default for JsonRpcStrictResponseOptions {
    fn default() -> Self {
        Self::new()
    }
}

impl JsonRpcStrictResponseOptions {
    /// 构造默认严格响应选项：成功只认 HTTP 200，拒绝未知字段、重复字段与 `result`/`error` 并存，并在非 2xx JSON-RPC 错误下同样核对 `id` 与 envelope。
    pub fn new() -> Self {
        Self {
            require_http_200: true,
            reject_unknown_fields: true,
            reject_duplicate_fields: true,
            strict_error_envelope: true,
        }
    }

    /// 是否要求成功响应必须为 HTTP 200 OK（默认 `true`；201/202/204 等非 200 2xx 均被拒绝）。
    #[must_use]
    pub fn with_require_http_200(mut self, required: bool) -> Self {
        self.require_http_200 = required;
        self
    }

    /// 是否拒绝响应顶层或 `error` 对象中的未知字段（默认 `true`）。
    #[must_use]
    pub fn with_reject_unknown_fields(mut self, reject: bool) -> Self {
        self.reject_unknown_fields = reject;
        self
    }

    /// 是否递归拒绝响应 JSON 中任意对象层级的重复字段（默认 `true`）。
    #[must_use]
    pub fn with_reject_duplicate_fields(mut self, reject: bool) -> Self {
        self.reject_duplicate_fields = reject;
        self
    }

    /// 是否严格核对 `error` 对象字段集合与非 2xx JSON-RPC 错误 envelope 的 `id`（默认 `true`）。
    #[must_use]
    pub fn with_strict_error_envelope(mut self, strict: bool) -> Self {
        self.strict_error_envelope = strict;
        self
    }

    pub fn is_http_200_required(&self) -> bool {
        self.require_http_200
    }

    pub fn should_reject_unknown_fields(&self) -> bool {
        self.reject_unknown_fields
    }

    pub fn should_reject_duplicate_fields(&self) -> bool {
        self.reject_duplicate_fields
    }

    pub fn is_strict_error_envelope(&self) -> bool {
        self.strict_error_envelope
    }
}

pub(super) fn parse_strict_success(
    response: &HttpResponse,
    expected_id: &JsonRpcId,
    options: &JsonRpcStrictResponseOptions,
) -> Result<Value, JsonRpcClientError> {
    if options.is_http_200_required() && response.status() != StatusCode::OK {
        return Err(JsonRpcClientError::Protocol {
            reason: format!(
                "strict JSON-RPC response requires HTTP 200 OK, got {}",
                response.status()
            ),
        });
    }
    let value = parse_json_bytes(response.bytes(), options)?;
    match validate_envelope(value, expected_id, options, true)? {
        EnvelopeOutcome::Result(result) => Ok(result),
        EnvelopeOutcome::Error(error) => Err(JsonRpcClientError::Remote(error)),
    }
}

pub(super) fn parse_strict_non_2xx(
    response: HttpResponse,
    expected_id: &JsonRpcId,
    options: &JsonRpcStrictResponseOptions,
) -> JsonRpcClientError {
    let status = response.status();
    let bytes = response.bytes();
    if bytes.is_empty() {
        return build_http_status(response, status, None, None);
    }
    let parsed = match parse_json_bytes(bytes, options) {
        Ok(value) => Some(value),
        Err(JsonRpcClientError::Protocol { reason }) if reason.starts_with("duplicate field") => {
            return JsonRpcClientError::Protocol { reason };
        }
        Err(_) => None,
    };
    let Some(value) = parsed else {
        return build_http_status(response, status, None, None);
    };
    let looks_like_jsonrpc = value.as_object().is_some_and(|obj| {
        obj.contains_key("jsonrpc") || (obj.contains_key("result") && obj.contains_key("error"))
    });
    if looks_like_jsonrpc && options.is_strict_error_envelope() {
        match validate_envelope(value.clone(), expected_id, options, false) {
            Ok(EnvelopeOutcome::Error(error)) => {
                return build_http_status(response, status, Some(error), Some(value));
            }
            Ok(EnvelopeOutcome::Result(_)) => {
                return JsonRpcClientError::Protocol {
                    reason: format!(
                        "non-2xx HTTP {status} JSON-RPC response must not return result"
                    ),
                };
            }
            Err(protocol_err) => return protocol_err,
        }
    }
    let remote = super::error::parse_remote_error(&value, Some(expected_id));
    build_http_status(response, status, remote, Some(value))
}

fn build_http_status(
    response: HttpResponse,
    status: StatusCode,
    remote: Option<JsonRpcError>,
    body: Option<Value>,
) -> JsonRpcClientError {
    let transport = match response.require_success() {
        Err(error) => error,
        Ok(_) => unreachable!("build_http_status is only called for non-2xx responses"),
    };
    JsonRpcClientError::HttpStatus {
        status,
        remote: remote.map(Box::new),
        body: body.map(Box::new),
        transport: Box::new(transport),
    }
}

fn parse_json_bytes(
    bytes: &[u8],
    options: &JsonRpcStrictResponseOptions,
) -> Result<Value, JsonRpcClientError> {
    if options.should_reject_duplicate_fields() {
        parse_json_rejecting_duplicates(bytes).map_err(|error| match error {
            StrictJsonError::DuplicateKey(key) => JsonRpcClientError::Protocol {
                reason: format!("duplicate field `{key}` in JSON-RPC response"),
            },
            StrictJsonError::Syntax => JsonRpcClientError::Protocol {
                reason: "invalid JSON in JSON-RPC response".to_owned(),
            },
        })
    } else {
        serde_json::from_slice(bytes).map_err(|_| JsonRpcClientError::Protocol {
            reason: "invalid JSON in JSON-RPC response".to_owned(),
        })
    }
}

enum EnvelopeOutcome {
    Result(Value),
    Error(JsonRpcError),
}

fn validate_envelope(
    value: Value,
    expected_id: &JsonRpcId,
    options: &JsonRpcStrictResponseOptions,
    allow_result: bool,
) -> Result<EnvelopeOutcome, JsonRpcClientError> {
    let Value::Object(mut object) = value else {
        return Err(JsonRpcClientError::Protocol {
            reason: "JSON-RPC response must be a JSON object".to_owned(),
        });
    };
    let version = object.remove("jsonrpc");
    if version.as_ref().and_then(Value::as_str) != Some(JSONRPC_VERSION) {
        return Err(JsonRpcClientError::Protocol {
            reason: format!("unsupported jsonrpc version {version:?}"),
        });
    }
    let raw_id = object
        .remove("id")
        .ok_or_else(|| JsonRpcClientError::Protocol {
            reason: "missing response id".to_owned(),
        })?;
    let response_id = parse_response_id(raw_id)?;
    if &response_id != expected_id {
        return Err(JsonRpcClientError::Protocol {
            reason: format!("response id {response_id:?} did not match request id {expected_id:?}"),
        });
    }
    let result_field = object.remove("result");
    let error_field = object.remove("error");
    if options.should_reject_unknown_fields() {
        if let Some((unknown, _)) = object.into_iter().next() {
            return Err(JsonRpcClientError::Protocol {
                reason: format!("unknown field `{unknown}` in JSON-RPC response"),
            });
        }
    }
    match (result_field, error_field) {
        (Some(result), None) => {
            if !allow_result {
                return Err(JsonRpcClientError::Protocol {
                    reason: "non-2xx JSON-RPC response must contain error, not result".to_owned(),
                });
            }
            Ok(EnvelopeOutcome::Result(result))
        }
        (None, Some(error_value)) => {
            let error = parse_error_object(error_value, options)?;
            Ok(EnvelopeOutcome::Error(error))
        }
        (Some(_), Some(_)) => Err(JsonRpcClientError::Protocol {
            reason: "JSON-RPC response must not contain both result and error".to_owned(),
        }),
        (None, None) => Err(JsonRpcClientError::Protocol {
            reason: "JSON-RPC response must contain exactly one of result or error".to_owned(),
        }),
    }
}

fn parse_response_id(raw: Value) -> Result<JsonRpcId, JsonRpcClientError> {
    match raw {
        Value::Null => Ok(JsonRpcId::Null),
        Value::String(text) => Ok(JsonRpcId::Text(text)),
        Value::Number(number) => {
            if let Some(signed) = number.as_i64() {
                Ok(JsonRpcId::Integer(signed))
            } else if let Some(unsigned) = number.as_u64() {
                Ok(JsonRpcId::Unsigned(unsigned))
            } else {
                Err(JsonRpcClientError::Protocol {
                    reason: "response id must not be fractional".to_owned(),
                })
            }
        }
        _ => Err(JsonRpcClientError::Protocol {
            reason: "response id must be a string, integer or null".to_owned(),
        }),
    }
}

fn parse_error_object(
    value: Value,
    options: &JsonRpcStrictResponseOptions,
) -> Result<JsonRpcError, JsonRpcClientError> {
    let Value::Object(mut object) = value else {
        return Err(JsonRpcClientError::Protocol {
            reason: "JSON-RPC error field must be a JSON object".to_owned(),
        });
    };
    let code = parse_error_code(&mut object)?;
    let Some(Value::String(message)) = object.remove("message") else {
        return Err(JsonRpcClientError::Protocol {
            reason: "JSON-RPC error.message must be a string".to_owned(),
        });
    };
    let data = object.remove("data");
    if (options.should_reject_unknown_fields() || options.is_strict_error_envelope())
        && !object.is_empty()
    {
        if let Some((unknown, _)) = object.into_iter().next() {
            return Err(JsonRpcClientError::Protocol {
                reason: format!("unknown field `{unknown}` in JSON-RPC error object"),
            });
        }
    }
    let mut error = JsonRpcError::new(code, message);
    if let Some(data) = data {
        error = error.with_data(data);
    }
    Ok(error)
}

fn parse_error_code(object: &mut Map<String, Value>) -> Result<i64, JsonRpcClientError> {
    let Some(Value::Number(number)) = object.remove("code") else {
        return Err(JsonRpcClientError::Protocol {
            reason: "JSON-RPC error.code must be an integer".to_owned(),
        });
    };
    number.as_i64().ok_or_else(|| JsonRpcClientError::Protocol {
        reason: "JSON-RPC error.code must be a 64-bit integer".to_owned(),
    })
}
