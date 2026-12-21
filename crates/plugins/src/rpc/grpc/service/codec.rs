//! gRPC 动态 protobuf 消息与 JSON 之间的编解码辅助。

use super::frame::envelope;
use crate::rpc::grpc::Method;
use bytes::Bytes;
use kxed_core::AppErr;
use prost::Message;
use prost_reflect::{DynamicMessage, Kind, MessageDescriptor, SerializeOptions};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn decode_input(
    method: &Method,
    payload: &Bytes,
    omittable_repeated: &BTreeMap<String, BTreeSet<String>>,
) -> Result<Value, AppErr> {
    let message = DynamicMessage::decode(method.input.clone(), payload.as_ref()).map_err(|e| {
        AppErr::bad_request(format!(
            "the gRPC payload does not match `{}`: {e}",
            method.input.full_name()
        ))
    })?;
    let options = SerializeOptions::new()
        .skip_default_fields(false)
        .stringify_64_bit_integers(false)
        .use_proto_field_name(true);
    let mut input = message
        .serialize_with_options(serde_json::value::Serializer, &options)
        .map_err(|e| {
            AppErr::bad_request(format!("the gRPC payload cannot be read as JSON: {e}"))
        })?;
    strip_omittable_empty_repeated(&method.input, &mut input, omittable_repeated);
    if method.wrap_input {
        input = input.get("value").cloned().unwrap_or(Value::Null);
    }
    Ok(input)
}

/// 原生 proto3 `repeated` 在线缆上无法区分缺席与显式 `[]`：仅对非 `required`（如 `Option<Vec<T>>`）的空数组按缺席剥离。
fn strip_omittable_empty_repeated(
    desc: &MessageDescriptor,
    value: &mut Value,
    omittable_repeated: &BTreeMap<String, BTreeSet<String>>,
) {
    let Some(map) = value.as_object_mut() else {
        return;
    };
    if let Some(fields) = omittable_repeated.get(desc.full_name()) {
        for name in fields {
            if map
                .get(name)
                .and_then(Value::as_array)
                .is_some_and(Vec::is_empty)
            {
                map.remove(name);
            }
        }
    }
    for field in desc.fields() {
        let Kind::Message(nested) = field.kind() else {
            continue;
        };
        let Some(entry) = map.get_mut(field.name()) else {
            continue;
        };
        if field.is_list() {
            if let Some(items) = entry.as_array_mut() {
                for item in items {
                    strip_omittable_empty_repeated(&nested, item, omittable_repeated);
                }
            }
        } else {
            strip_omittable_empty_repeated(&nested, entry, omittable_repeated);
        }
    }
}

pub(super) fn encode(
    descriptor: &MessageDescriptor,
    value: &Value,
    wrap: bool,
) -> Result<Bytes, AppErr> {
    let value = if wrap {
        serde_json::json!({ "value": value.clone() })
    } else {
        value.clone()
    };
    let message = DynamicMessage::deserialize(descriptor.clone(), value).map_err(|error| {
        AppErr::internal(format!(
            "the procedure value is not a valid message: {error}"
        ))
    })?;
    let mut payload = Vec::new();
    message
        .encode(&mut payload)
        .map_err(|error| AppErr::internal(format!("the message cannot be encoded: {error}")))?;
    Ok(envelope(&payload))
}
