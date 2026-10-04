use super::super::*;
use crate::{
    AssetDescriptor, AssetDescriptorSource, CommandError, ComponentFuture, Html, ScriptOrder,
};
use serde_json::{json, Map, Value};

pub(super) struct InvalidOutput;

impl LiveComponent for InvalidOutput {
    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        context.patch("region", Html::text("patched"));
        context.effect(Effect::Custom {
            kind: "morph".to_string(),
            payload: json!({}),
        });
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text("authoritative")
    }
}

pub(super) struct UnsafeAsset;

impl LiveComponent for UnsafeAsset {
    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text("unsafe")
    }

    fn styles(&self) -> Vec<crate::Style> {
        vec![crate::style!(remote: "data:text/css,body{}")]
    }
}

pub(super) fn response() -> ServerMessage {
    ServerMessage {
        version: PROTOCOL_VERSION,
        page: "page".to_string(),
        connection: None,
        csrf: None,
        event_id: None,
        revision: 1,
        returns: Vec::new(),
        dispatches: Vec::new(),
        error: None,
        assets: Vec::new(),
        effects: Vec::new(),
    }
}

pub(super) fn with_effect(effect: Effect) -> ServerMessage {
    ServerMessage {
        effects: vec![effect],
        ..response()
    }
}

pub(super) fn with_asset(asset: AssetDescriptor) -> ServerMessage {
    ServerMessage {
        assets: vec![asset],
        ..response()
    }
}

pub(super) fn with_return(value: Value) -> ServerMessage {
    ServerMessage {
        returns: vec![value],
        ..response()
    }
}

pub(super) fn asset(url: &'static str) -> AssetDescriptor {
    AssetDescriptor::Script {
        key: "remote".to_string(),
        source: AssetDescriptorSource::Remote { url: url.into() },
        defer: true,
        module: false,
        order: ScriptOrder::Application,
    }
}

pub(super) fn command_error(operation_index: usize) -> CommandError {
    CommandError {
        code: "component_internal".to_string(),
        message: String::new(),
        operation_index,
        target: "field".to_string(),
        field: None,
        detail: None,
    }
}

pub(super) fn nested_arrays(count: usize) -> Value {
    (0..count).fold(Value::Null, |value, _| Value::Array(vec![value]))
}

pub(super) fn object_with(count: usize) -> Map<String, Value> {
    (0..count)
        .map(|index| (format!("key-{index}"), Value::Null))
        .collect()
}

pub(super) fn response_with_shared_nodes(last_items: usize) -> ServerMessage {
    let mut returns = (0..15)
        .map(|_| Value::Array(vec![Value::Null; 4_095]))
        .collect::<Vec<_>>();
    returns.push(Value::Array(vec![Value::Null; last_items]));
    ServerMessage {
        returns,
        ..response()
    }
}
