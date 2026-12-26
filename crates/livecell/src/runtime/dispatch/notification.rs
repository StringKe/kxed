use super::{Handled, remember_processed};
use crate::runtime::{LivecellRuntime, PageState, RuntimeError};
use crate::{ClientKind, ClientMessage, DecodedMessage, PROTOCOL_VERSION, ServerMessage};

impl LivecellRuntime {
    pub(super) async fn handle_notification(
        &self,
        message: DecodedMessage,
        state: &mut PageState,
    ) -> Result<Handled, RuntimeError> {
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
        let supports_region_patch = crate::runtime::current_client_region_patch_cap()
            .unwrap_or(state.supports_region_patch);
        let assets = crate::runtime::delivery::response_descriptors(
            &delivery.assets,
            &[&delivery.view_assets],
            supports_region_patch,
        );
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
                assets,
                effects: vec![delivery.effect],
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

pub(super) fn is_notification_command(message: &ClientMessage) -> bool {
    message.kind == ClientKind::Event
        && message.updates.is_empty()
        && message.calls.len() == 1
        && matches!(
            message.calls[0].method.as_str(),
            "$notifications.read" | "$notifications.close"
        )
}
