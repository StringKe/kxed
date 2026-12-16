use super::*;
use crate::ComponentCall;
use kxed_view::prelude::*;
use serde_json::json;

struct OriginPage {
    tick: u32,
}

impl LiveComponent for OriginPage {
    async fn event(
        &mut self,
        _event: ComponentEvent,
        _ctx: &mut EventCtx<'_>,
    ) -> crate::LiveResult {
        self.tick += 1;
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
        let viewer = ctx.viewer();
        let host = viewer.and_then(|v| v.request_host()).unwrap_or("none");
        let csrf = viewer.and_then(|v| v.csrf_token()).unwrap_or("none");
        let tick = self.tick;
        view! { <p>{format!("{host}|{csrf}|{tick}")}</p> }
    }
}

#[tokio::test]
async fn event_rerender_keeps_origin_and_csrf_of_mounted_viewer() {
    let rt = LivecellRuntime::default();
    rt.page("/origin", || OriginPage { tick: 0 }).unwrap();
    let mounted_viewer = Viewer::authenticated("alice")
        .with_request_host("a.example")
        .with_csrf_token("tok");
    let mounted = rt.mount("/origin", None, mounted_viewer).await.unwrap();
    assert!(mounted.html.contains("a.example|tok|0"));

    let message = ClientMessage {
        version: PROTOCOL_VERSION,
        page: mounted.page.clone(),
        connection: mounted.connection.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        event_id: "e1".to_owned(),
        revision: mounted.revision,
        kind: ClientKind::Event,
        target: "tick".to_owned(),
        payload: json!({}),
        updates: Vec::new(),
        calls: vec![ComponentCall {
            method: "tick".to_owned(),
            params: Vec::new(),
            metadata: json!({}),
        }],
        last_applied_seq: None,
    };
    let command_viewer = Viewer::authenticated("alice");
    let response = rt.handle(message, &command_viewer).await.unwrap();
    let effects = format!("{:?}", response.effects);
    assert!(effects.contains("a.example|tok|1"), "{effects}");
}
