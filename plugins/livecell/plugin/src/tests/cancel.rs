use crate::handle_detached;
use kxed_livecell::{
    ClientKind, ClientMessage, ComponentCall, ComponentEvent, ComponentFuture, EventContext, Html,
    LiveComponent, LivecellLimits, LivecellRuntime, RenderContext, Viewer, PROTOCOL_VERSION,
};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;

#[derive(Clone, Default)]
struct Gate {
    entered: Arc<Notify>,
    release: Arc<Notify>,
    runs: Arc<AtomicUsize>,
}

impl LiveComponent for Gate {
    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            self.runs.fetch_add(1, Ordering::SeqCst);
            self.entered.notify_one();
            self.release.notified().await;
            Ok(())
        })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text("gate")
    }
}

#[tokio::test]
async fn a_caller_dropped_mid_event_does_not_make_the_replay_run_the_handler_again() {
    let runtime = LivecellRuntime::try_new(LivecellLimits::default()).unwrap();
    let gate = Gate::default();
    let factory = gate.clone();
    runtime.page("/gate", move || factory.clone()).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/gate", None, viewer.clone()).await.unwrap();
    let message = ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        revision: mounted.revision,
        event_id: "once".to_string(),
        kind: ClientKind::Event,
        target: "$batch".to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls: vec![ComponentCall {
            method: "go".to_string(),
            params: Vec::new(),
            metadata: json!({}),
        }],
    };

    let first = handle_detached(&runtime, message.clone(), &viewer);
    tokio::select! {
        result = first => panic!("the handler must stay parked on the gate: {result:?}"),
        () = gate.entered.notified() => {}
    }
    gate.release.notify_one();
    let replay = tokio::time::timeout(
        Duration::from_secs(5),
        handle_detached(&runtime, message, &viewer),
    )
    .await
    .unwrap()
    .unwrap();

    assert_eq!(gate.runs.load(Ordering::SeqCst), 1);
    assert_eq!(replay.error, None);
    assert_eq!(replay.revision, mounted.revision + 1);
}
