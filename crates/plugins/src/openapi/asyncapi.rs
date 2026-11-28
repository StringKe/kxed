//! AsyncAPI 3 文档：每个带 `#[subscription(topic = ..)]` 的对外 procedure 一个 channel，列出事件名、元素 schema 与交付语义；可用传输是 SSE、WS、TCP 与 gRPC。

use kxed_runtime::procedure::{public_list, schema, Delivery};
use serde_json::{json, Map, Value};

/// `version` 写进 `info.version`，与 OpenAPI 的接口版本同源。
pub(crate) fn build(version: &str) -> Result<Value, String> {
    let mut channels = Map::new();
    let mut operations = Map::new();
    let mut messages = Map::new();
    let mut schemas = Map::new();
    for descriptor in public_list() {
        let Some(event) = descriptor.event else {
            continue;
        };
        let name = (event.name)().into_owned();
        let set = schema::normalize(&(descriptor.output)())
            .map_err(|reason| format!("procedure `{}`: output schema {reason}", descriptor.name))?;
        schemas.extend(set.types);
        let channel = event.topic;
        let delivery = match event.delivery {
            Delivery::Ordered => "ordered",
            Delivery::Lossy => "lossy",
            Delivery::Reliable => "reliable",
        };
        channels.entry(channel.to_owned()).or_insert_with(|| {
            json!({
                "address": channel,
                "messages": { name.clone(): { "$ref": format!("#/components/messages/{name}") } },
                "x-kxed-delivery": delivery,
                "x-kxed-transports": ["sse", "ws", "tcp", "grpc"],
            })
        });
        messages.insert(name.clone(), json!({ "name": name, "payload": set.root }));
        operations.insert(
            descriptor.name.to_owned(),
            json!({
                "action": "receive",
                "channel": { "$ref": format!("#/channels/{channel}") },
                "messages": [{ "$ref": format!("#/channels/{channel}/messages/{name}") }],
                "x-kxed-delivery": delivery,
            }),
        );
    }
    Ok(json!({
        "asyncapi": "3.0.0",
        "info": { "title": "kxed procedures", "version": version },
        "channels": channels,
        "operations": operations,
        "components": { "messages": messages, "schemas": schemas },
    }))
}
