use super::*;
use crate::{escape_text, ComponentCall, ComponentFuture, Html};
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) struct Counter {
    pub(super) value: u64,
    pub(super) dropped: Arc<AtomicBool>,
}

impl LiveComponent for Counter {
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        context.subscribe("public:counters");
        Box::pin(async { Ok(()) })
    }

    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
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
        })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        Html::dangerously_from_raw(format!(
            "<p>{}</p><div data-livecell-id=\"{}\">{}</div>",
            escape_text(context.validation_error("name").unwrap_or_default()),
            escape_text(context.component_id()),
            self.value
        ))
    }

    fn query<'a>(
        &'a self,
        event: ComponentEvent,
        context: &'a mut crate::QueryContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            if event.target != "value" {
                return Err(crate::LiveError::not_found("unknown query"));
            }
            context.return_value(self.value);
            Ok(())
        })
    }

    fn drop_component<'a>(&'a mut self) -> ComponentFuture<'a> {
        self.dropped.store(true, Ordering::Release);
        Box::pin(async { Ok(()) })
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
