use super::{remember_processed, Handled};
use crate::runtime::{LivecellRuntime, PageState, RuntimeError};
use crate::store::PartError;
use crate::{ComponentEvent, ComponentOperation, DecodedMessage, ServerMessage, PROTOCOL_VERSION};
use serde_json::Value;

/// 长字段分片的处理结论。
pub(super) enum Parts {
    /// 这条消息不带分片。
    Whole,
    /// 最后一片到齐，这是拼好的取值。
    Complete(String),
    /// 中间的一片已暂存，只回执 revision。
    Pending,
}

/// 分片消息只有一条更新，协议校验保证了这一点。
pub(super) fn collect(
    state: &mut PageState,
    message: &DecodedMessage,
) -> Result<Parts, RuntimeError> {
    let Some((update, part)) = message
        .updates
        .iter()
        .find_map(|update| update.part.map(|part| (update, part)))
    else {
        return Ok(Parts::Whole);
    };
    state.long.adopt(&state.collections);
    let chunk = update.value.as_str().unwrap_or_default();
    match state.long.collect(&update.path, part, chunk) {
        Ok(Some(value)) => Ok(Parts::Complete(value)),
        Ok(None) => Ok(Parts::Pending),
        // 整条命令失败，浏览器不再发后面的分片与动作调用。
        Err(PartError::OutOfOrder) => Err(RuntimeError::InvalidMessage),
        Err(PartError::TooLong(limit)) => Err(RuntimeError::ResourceLimit {
            resource: "long field bytes",
            limit,
        }),
    }
}

/// 按消息顺序展开成逐项操作；`assembled` 是分片拼好的取值，代替那条更新自带的一片。
pub(super) fn operations(
    message: &DecodedMessage,
    mut assembled: Option<String>,
) -> Vec<ComponentEvent> {
    let mut operations = Vec::with_capacity(message.updates.len() + message.calls.len());
    for update in &message.updates {
        let value = assembled
            .take()
            .map_or_else(|| update.value.clone(), Value::String);
        operations.push(update_event(&update.path, value));
    }
    for call in &message.calls {
        let payload = match call.params.as_slice() {
            [] => serde_json::json!({}),
            [payload] if call.metadata.is_null() || call.metadata == serde_json::json!({}) => {
                payload.clone()
            }
            _ => serde_json::json!({"params": call.params, "metadata": call.metadata}),
        };
        operations.push(ComponentEvent {
            target: call.method.clone(),
            payload,
            operation: ComponentOperation::Call {
                params: call.params.clone(),
                metadata: call.metadata.clone(),
            },
        });
    }
    operations
}

/// 一条字段更新对应的组件事件。
pub(in crate::runtime) fn update_event(path: &str, value: Value) -> ComponentEvent {
    ComponentEvent {
        target: path.to_string(),
        payload: serde_json::json!({"value": value}),
        operation: ComponentOperation::Update { value },
    }
}

impl PageState {
    /// 这次写入可用的 store 预算：`limit` 之外，长字段的长度另计。
    pub(in crate::runtime) fn store_limit(
        &mut self,
        event: &ComponentEvent,
        limit: usize,
    ) -> usize {
        self.long.adopt(&self.collections);
        let incoming = match &event.operation {
            ComponentOperation::Update { value } => Some((event.target.as_str(), value)),
            _ => None,
        };
        self.long.store_limit(&self.field_store, incoming, limit)
    }
}

impl LivecellRuntime {
    /// 取值还没写入，页面不重渲染：浏览器里保留着它自己的值。
    pub(super) fn acknowledge_part(
        &self,
        message: DecodedMessage,
        state: &mut PageState,
    ) -> Result<Handled, RuntimeError> {
        state.revision = state.revision.saturating_add(1);
        let response = self.inner.finalize_command_response(
            ServerMessage {
                version: PROTOCOL_VERSION,
                page: message.page.clone(),
                connection: None,
                csrf: None,
                event_id: Some(message.event_id.clone()),
                revision: state.revision,
                returns: Vec::new(),
                dispatches: Vec::new(),
                error: None,
                assets: Vec::new(),
                effects: Vec::new(),
            },
            1,
        )?;
        Ok(remember_processed(
            state,
            message,
            response,
            &self.inner.config,
        ))
    }
}
