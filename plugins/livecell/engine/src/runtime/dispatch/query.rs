use super::{remember_processed, Handled};
use crate::runtime::{LivecellRuntime, PageState, RuntimeError};
use crate::{
    ComponentEvent, ComponentOperation, DecodedMessage, QueryContext, ServerMessage, Viewer,
};

impl LivecellRuntime {
    pub(super) async fn handle_query(
        &self,
        message: DecodedMessage,
        state: &mut PageState,
        viewer: &Viewer,
    ) -> Result<Handled, RuntimeError> {
        let mut operations = Vec::with_capacity(message.calls.len());
        for call in &message.calls {
            operations.push(ComponentEvent {
                target: call.method.clone(),
                payload: serde_json::json!({"params": call.params, "metadata": call.metadata}),
                operation: ComponentOperation::Call {
                    params: call.params.clone(),
                    metadata: call.metadata.clone(),
                },
            });
        }
        let mut context = QueryContext::new(viewer);
        let mut returns = Vec::with_capacity(operations.len());
        for event in operations {
            state
                .component
                .query(event, &mut context)
                .await
                .map_err(RuntimeError::Component)?;
            returns.push(
                context
                    .take_return_value()
                    .unwrap_or(serde_json::Value::Null),
            );
        }
        let response = self.inner.finalize_command_response(
            ServerMessage {
                version: crate::PROTOCOL_VERSION,
                page: message.page.clone(),
                connection: None,
                csrf: None,
                event_id: Some(message.event_id.clone()),
                revision: state.revision,
                returns,
                dispatches: Vec::new(),
                error: None,
                assets: Vec::new(),
                effects: Vec::new(),
            },
            message.calls.len(),
        )?;
        Ok(remember_processed(
            state,
            message,
            response,
            &self.inner.config,
        ))
    }
}
