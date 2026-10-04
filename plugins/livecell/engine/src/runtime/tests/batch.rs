use super::*;
use crate::{
    ClientMessage, ComponentCall, ComponentEvent, ComponentFuture, Html, PROTOCOL_VERSION,
};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

struct PartialFailure {
    value: usize,
    first_calls: Arc<AtomicUsize>,
}

impl LiveComponent for PartialFailure {
    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            match event.target.as_str() {
                "first" => {
                    self.value += 1;
                    self.first_calls.fetch_add(1, Ordering::AcqRel);
                    context.return_value(self.value);
                    Ok(())
                }
                "fail" => Err(crate::LiveError::internal("second call failed")),
                _ => Err(crate::LiveError::not_found("unknown call")),
            }
        })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text(&format!("value={}", self.value))
    }
}

#[tokio::test]
async fn failed_batch_consumes_revision_and_replays_terminal_outcome() {
    let runtime = LivecellRuntime::default();
    let first_calls = Arc::new(AtomicUsize::new(0));
    let observed = first_calls.clone();
    runtime
        .page("/partial", move || PartialFailure {
            value: 0,
            first_calls: observed.clone(),
        })
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/partial", None, viewer.clone())
        .await
        .unwrap();
    let request = ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection,
        page: mounted.page,
        guard: None,
        csrf: mounted.csrf,
        revision: 0,
        event_id: "partial-1".to_string(),
        kind: ClientKind::Event,
        target: "$batch".to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls: vec![call("first"), call("fail")],
    };

    let first = runtime.handle(request.clone(), &viewer).await.unwrap();
    assert_eq!(first.revision, 1);
    assert_eq!(first.returns, [json!(1)]);
    assert_eq!(first_calls.load(Ordering::Acquire), 1);
    assert_eq!(first.error.as_ref().unwrap().code, "component_internal");
    assert_eq!(
        first.error.as_ref().unwrap().message,
        "livecell component failed"
    );
    assert_eq!(first.error.as_ref().unwrap().operation_index, 1);
    assert_eq!(first.error.as_ref().unwrap().target, "fail");
    let wire = serde_json::to_string(&first).unwrap();
    assert!(!wire.contains("second call failed"), "{wire}");
    assert_eq!(
        first.error.as_ref().unwrap().detail.as_deref(),
        Some("livecell component failed: second call failed")
    );
    assert!(matches!(&first.effects[0], Effect::Morph { html, .. } if html.contains("value=1")));

    let replay = runtime.handle(request.clone(), &viewer).await.unwrap();
    assert_eq!(replay, first);
    assert_eq!(first_calls.load(Ordering::Acquire), 1);

    let mut conflict = request.clone();
    conflict.calls.pop();
    assert_eq!(
        runtime.handle(conflict, &viewer).await,
        Err(RuntimeError::EventIdConflict)
    );

    let mut next = request;
    next.event_id = "partial-2".to_string();
    next.revision = 1;
    next.calls = vec![call("first")];
    let recovered = runtime.handle(next, &viewer).await.unwrap();
    assert_eq!(recovered.revision, 2);
    assert_eq!(recovered.error, None);
    assert_eq!(first_calls.load(Ordering::Acquire), 2);
}

fn call(method: &str) -> ComponentCall {
    ComponentCall {
        method: method.to_string(),
        params: Vec::new(),
        metadata: json!({}),
    }
}
