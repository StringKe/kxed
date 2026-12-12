use super::*;
use crate::{
    ClientMessage, ComponentCall, ComponentEvent, ComponentUpdate, RenderSink, PROTOCOL_VERSION,
};
use serde_json::json;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(Clone, Default)]
struct Fragile {
    runs: Arc<AtomicUsize>,
    render_panics: Arc<AtomicBool>,
}

impl LiveComponent for Fragile {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> crate::LiveResult {
        if event.target.starts_with("field:") {
            return Ok(());
        }
        self.runs.fetch_add(1, Ordering::SeqCst);
        match event.target.as_str() {
            "boom" => panic!("component event panicked"),
            _ => {
                self.render_panics.store(true, Ordering::SeqCst);
                Ok(())
            }
        }
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        assert!(
            !self.render_panics.load(Ordering::SeqCst),
            "component render panicked"
        );
        sink.buf.push_static("fragile");
    }
}

/// 重发同一 event_id 不能再跑一次业务副作用，page 也不能以半写状态继续服务。
async fn panics_once_and_retires(method: &str) {
    let runtime = LivecellRuntime::default();
    let component = Fragile::default();
    let runs = component.runs.clone();
    runtime.page("/fragile", move || component.clone()).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/fragile", None, viewer.clone())
        .await
        .unwrap();
    let message = ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        revision: mounted.revision,
        event_id: "panic-1".to_string(),
        kind: ClientKind::Event,
        target: "$batch".to_string(),
        payload: json!({}),
        updates: vec![ComponentUpdate {
            path: "field:note".to_string(),
            value: json!("draft"),
        }],
        calls: vec![ComponentCall {
            method: method.to_string(),
            params: Vec::new(),
            metadata: json!({}),
        }],
        last_applied_seq: None,
    };

    let first = runtime.handle(message.clone(), &viewer).await;
    assert!(
        matches!(first, Err(RuntimeError::Component(_))),
        "{first:?}"
    );
    assert_eq!(runtime.metrics_snapshot().pages, 0);
    assert_eq!(
        runtime.handle(message, &viewer).await,
        Err(RuntimeError::PageNotFound)
    );
    assert_eq!(runs.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_component_event_panic_retires_the_page_instead_of_rerunning_the_event() {
    panics_once_and_retires("boom").await;
}

#[tokio::test]
async fn a_component_render_panic_after_an_event_retires_the_page() {
    panics_once_and_retires("poison").await;
}
