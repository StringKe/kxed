use super::*;
use crate::{ComponentCall, ComponentFuture, ComponentUpdate};
use serde_json::json;

struct Form;

impl LiveComponent for Form {
    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::dangerously_from_raw("<form></form>")
    }
}

fn batch(mounted: &MountedPage, round: u64) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        revision: round,
        event_id: format!("batch-{round}"),
        kind: ClientKind::Event,
        target: "batch".to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls: Vec::new(),
    }
}

async fn store_len(runtime: &LivecellRuntime, page: &str) -> usize {
    let state = runtime
        .inner
        .pages
        .lock()
        .unwrap()
        .get(page)
        .unwrap()
        .clone();
    let state = state.lock().await;
    serde_json::to_vec(&*state.field_store).unwrap().len()
}

#[tokio::test]
async fn field_writes_stop_growing_the_page_store_at_its_byte_budget() {
    let runtime = LivecellRuntime::default();
    runtime.page("/form", || Form).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/form", None, viewer.clone()).await.unwrap();
    let value = json!("v".repeat(400));
    let mut rejected = None;
    for round in 0..64 {
        let mut message = batch(&mounted, round);
        message.updates = (0..128)
            .map(|n| ComponentUpdate {
                path: format!("field:k{round}x{n}"),
                value: value.clone(),
            })
            .collect();
        let response = runtime.handle(message, &viewer).await.unwrap();
        if let Some(error) = response.error {
            rejected = Some((round, error));
            break;
        }
    }
    let (round, error) = rejected.expect("the page store budget rejects further growth");
    assert_eq!(error.code, "resource_limit");
    assert_eq!(error.message, "Livecell field store bytes exceeds 1048576");
    let full = store_len(&runtime, &mounted.page).await;
    assert!(full <= 1024 * 1024, "store grew to {full} bytes");

    let mut again = batch(&mounted, round + 1);
    again.updates = vec![ComponentUpdate {
        path: "field:overflow".to_string(),
        value: json!("x".repeat(60 * 1024)),
    }];
    let response = runtime.handle(again, &viewer).await.unwrap();
    assert_eq!(response.error.unwrap().code, "resource_limit");
    assert_eq!(store_len(&runtime, &mounted.page).await, full);

    let mut shrink = batch(&mounted, round + 2);
    shrink.updates = vec![ComponentUpdate {
        path: "field:k0x0".to_string(),
        value: json!(""),
    }];
    let response = runtime.handle(shrink, &viewer).await.unwrap();
    assert_eq!(response.error, None);
    assert!(store_len(&runtime, &mounted.page).await < full);
}

#[tokio::test]
async fn field_add_stops_at_the_array_item_limit() {
    let runtime = LivecellRuntime::default();
    runtime.page("/form", || Form).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/form", None, viewer.clone()).await.unwrap();
    let mut rejected = None;
    for round in 0..40 {
        let mut message = batch(&mounted, round);
        message.calls = (0..128)
            .map(|_| ComponentCall {
                method: crate::FIELD_ADD.to_string(),
                params: vec![json!("rows")],
                metadata: json!({}),
            })
            .collect();
        let response = runtime.handle(message, &viewer).await.unwrap();
        if let Some(error) = response.error {
            rejected = Some(error);
            break;
        }
    }
    let error = rejected.expect("the item limit rejects further $field.add calls");
    assert_eq!(error.code, "resource_limit");
    assert_eq!(error.message, "Livecell field items exceeds 4096");
    let state = runtime
        .inner
        .pages
        .lock()
        .unwrap()
        .get(&mounted.page)
        .unwrap()
        .clone();
    let state = state.lock().await;
    assert_eq!(
        state.field_store["rows"].as_array().map(Vec::len),
        Some(4096)
    );
}
