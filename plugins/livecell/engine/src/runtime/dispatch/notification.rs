use super::remember_processed;
use crate::runtime::*;
use crate::{ClientMessage, PROTOCOL_VERSION};

impl LivecellRuntime {
    pub(super) async fn handle_notification(
        &self,
        message: ClientMessage,
        mut state: tokio::sync::MutexGuard<'_, PageState>,
    ) -> Result<ServerMessage, RuntimeError> {
        let id = message
            .calls
            .first()
            .and_then(|call| call.params.first())
            .and_then(|payload| payload.get("id"))
            .and_then(serde_json::Value::as_str)
            .ok_or(RuntimeError::InvalidNotification)?;
        let delivery = self.notification_action_delivery(
            &state.session,
            &message.page,
            id,
            message.calls[0].method == "$notifications.close",
        )?;
        state.revision = state.revision.saturating_add(1);
        let response = self.inner.finalize_command_response(
            ServerMessage {
                version: PROTOCOL_VERSION,
                page: message.page.clone(),
                connection: None,
                csrf: None,
                event_id: Some(message.event_id.clone()),
                revision: state.revision,
                returns: vec![serde_json::Value::Null],
                dispatches: Vec::new(),
                error: None,
                assets: delivery.assets.descriptors(),
                effects: vec![delivery.effect],
            },
            1,
        )?;
        remember_processed(
            &mut state,
            message.clone(),
            response.clone(),
            &self.inner.config,
        );
        self.remember_retired(message, state.viewer.clone(), response.clone());
        Ok(response)
    }
}

pub(super) fn is_notification_command(message: &ClientMessage) -> bool {
    message.kind == ClientKind::Event
        && message.updates.is_empty()
        && message.calls.len() == 1
        && matches!(
            message.calls[0].method.as_str(),
            "$notifications.read" | "$notifications.close"
        )
}
