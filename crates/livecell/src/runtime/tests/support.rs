use super::*;
use crate::{ComponentCall, LiveResult};
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) struct Counter {
    pub(super) value: u64,
    pub(super) dropped: Arc<AtomicBool>,
}

impl LiveComponent for Counter {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        ctx.subscribe("public:counters");
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match event.target.as_str() {
            "increment" => {
                self.value += 1;
                ctx.notify("success", "incremented");
                ctx.return_value(self.value);
                ctx.dispatch_self("counter:incremented", [json!(self.value)]);
                Ok(())
            }
            "validate" => {
                ctx.add_error("name", "Name is required");
                Ok(())
            }
            "set" => {
                self.value = event.payload["value"].as_u64().unwrap_or_default();
                Ok(())
            }
            _ => Err(crate::LiveError::not_found("unknown event")),
        }
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
        crate::Lazy::new(move |sink| {
            sink.buf.push_static("<p>");
            sink.buf
                .push_escaped(ctx.validation_error("name").unwrap_or_default());
            sink.buf.push_static("</p><div data-livecell-id=\"");
            sink.buf.push_attr_escaped(ctx.component_id());
            sink.buf.push_static("\">");
            sink.buf.push_u64(self.value);
            sink.buf.push_static("</div>");
        })
    }

    async fn query(&self, event: ComponentEvent, ctx: &mut crate::QueryCtx<'_>) -> LiveResult {
        if event.target != "value" {
            return Err(crate::LiveError::not_found("unknown query"));
        }
        ctx.return_value(self.value);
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
        last_applied_seq: None,
    }
}
