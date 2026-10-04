use super::*;
use crate::{ComponentCall, ComponentFuture};
use serde_json::json;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

struct RedirectPage(Arc<AtomicU64>);

impl LiveComponent for RedirectPage {
    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        let saves = self.0.clone();
        Box::pin(async move {
            if event.target != "save" {
                return Err(crate::LiveError::not_found("unknown event"));
            }
            saves.fetch_add(1, Ordering::AcqRel);
            context.redirect("/done");
            Ok(())
        })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text("form")
    }
}

#[tokio::test]
async fn successful_action_can_return_a_browser_redirect() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/form", || RedirectPage(Arc::new(AtomicU64::new(0))))
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/form", None, viewer.clone()).await.unwrap();
    let response = runtime
        .handle(
            ClientMessage {
                version: PROTOCOL_VERSION,
                connection: mounted.connection,
                page: mounted.page,
                guard: None,
                csrf: mounted.csrf,
                revision: mounted.revision,
                event_id: "save-1".to_string(),
                kind: ClientKind::Event,
                target: "save".to_string(),
                payload: json!({}),
                updates: Vec::new(),
                calls: vec![ComponentCall {
                    method: "save".to_string(),
                    params: Vec::new(),
                    metadata: json!({}),
                }],
            },
            &viewer,
        )
        .await
        .unwrap();

    assert_eq!(response.revision, 1);
    assert!(matches!(
        response.effects.first(),
        Some(Effect::Morph { .. })
    ));
    assert!(response
        .effects
        .iter()
        .any(|effect| matches!(effect, Effect::Redirect { url } if url == "/done")));
}

#[tokio::test]
async fn redirect_event_id_replays_after_drop_without_saving_twice() {
    let runtime = LivecellRuntime::default();
    let saves = Arc::new(AtomicU64::new(0));
    let page_saves = saves.clone();
    runtime
        .page("/form", move || RedirectPage(page_saves.clone()))
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/form", None, viewer.clone()).await.unwrap();
    let message = ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        revision: mounted.revision,
        event_id: "save-1".to_string(),
        kind: ClientKind::Event,
        target: "save".to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls: vec![ComponentCall {
            method: "save".to_string(),
            params: Vec::new(),
            metadata: json!({}),
        }],
    };
    let first = runtime.handle(message.clone(), &viewer).await.unwrap();
    assert_eq!(saves.load(Ordering::Acquire), 1);
    runtime.drop_page(&mounted.page).await.unwrap();
    let replay = runtime.handle(message, &viewer).await.unwrap();
    assert_eq!(saves.load(Ordering::Acquire), 1);
    assert_eq!(first.event_id, replay.event_id);
    assert!(replay
        .effects
        .iter()
        .any(|effect| matches!(effect, Effect::Redirect { url } if url == "/done")));
}
