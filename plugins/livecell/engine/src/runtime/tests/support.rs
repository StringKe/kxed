use super::*;
use crate::{escape_text, ComponentCall, Html, LiveResult};
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) struct Counter {
    pub(super) value: u64,
    pub(super) dropped: Arc<AtomicBool>,
}

impl LiveComponent for Counter {
    async fn mount(&mut self, context: &mut MountContext<'_>) -> LiveResult {
        context.subscribe("public:counters");
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, context: &mut EventContext<'_>) -> LiveResult {
        match event.target.as_str() {
            "increment" => {
                self.value += 1;
                context.notify("success", "incremented");
                context.return_value(self.value);
                context.dispatch_self("counter:incremented", [json!(self.value)]);
                Ok(())
            }
            "validate" => {
                context.invalidate("name", "Name is required");
                Ok(())
            }
            "set" => {
                self.value = event.payload["value"].as_u64().unwrap_or_default();
                Ok(())
            }
            _ => Err(crate::LiveError::not_found("unknown event")),
        }
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        Html::dangerously_from_raw(format!(
            "<p>{}</p><div data-livecell-id=\"{}\">{}</div>",
            escape_text(context.validation_error("name").unwrap_or_default()),
            escape_text(context.component_id()),
            self.value
        ))
    }

    async fn query(
        &self,
        event: ComponentEvent,
        context: &mut crate::QueryContext<'_>,
    ) -> LiveResult {
        if event.target != "value" {
            return Err(crate::LiveError::not_found("unknown query"));
        }
        context.return_value(self.value);
        Ok(())
    }

    async fn drop_component(&mut self) -> LiveResult {
        self.dropped.store(true, Ordering::Release);
        Ok(())
    }
}

pub(super) fn message(mounted: &MountedPage) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        revision: mounted.revision,
        event_id: "event-1".to_string(),
        kind: ClientKind::Event,
        target: "increment".to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls: vec![ComponentCall {
            method: "increment".to_string(),
            params: Vec::new(),
            metadata: json!({}),
        }],
    }
}
