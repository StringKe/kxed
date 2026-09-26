use super::*;
use crate::ComponentFuture;
use serde_json::json;

const WIDE_TEXT_BYTES: usize = 20_000;

struct Wide;

impl LiveComponent for Wide {
    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text(&"w".repeat(WIDE_TEXT_BYTES))
    }
}

fn limits() -> LivecellLimits {
    LivecellLimits {
        max_response_bytes: 64 * 1024,
        max_html_bytes: 60 * 1024,
        max_processed_bytes: 40 * 1024,
        max_replay_bytes: 100 * 1024,
        ..LivecellLimits::default()
    }
}

fn event(mounted: &MountedPage, round: u64) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        revision: round,
        event_id: format!("wide-{round}"),
        kind: ClientKind::Event,
        target: "$batch".to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls: vec![crate::ComponentCall {
            method: "touch".to_string(),
            params: Vec::new(),
            metadata: json!({}),
        }],
    }
}

async fn run_events(runtime: &LivecellRuntime, rounds: u64) -> (MountedPage, ServerMessage) {
    runtime.page("/wide", || Wide).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/wide", None, viewer.clone()).await.unwrap();
    let mut last = None;
    for round in 0..rounds {
        let response = runtime
            .handle(event(&mounted, round), &viewer)
            .await
            .unwrap();
        assert_eq!(response.error, None);
        last = Some(response);
    }
    (mounted, last.expect("at least one round"))
}

#[tokio::test]
async fn the_per_page_dedup_ring_stays_within_its_own_byte_budget_below_the_response_limit() {
    let runtime = LivecellRuntime::try_new(limits()).unwrap();
    let (mounted, last) = run_events(&runtime, 16).await;
    let state = runtime
        .inner
        .pages
        .lock()
        .unwrap()
        .get(&mounted.page)
        .unwrap()
        .clone();
    let state = state.lock().await;
    let kept: usize = state
        .processed
        .iter()
        .map(|processed| serde_json::to_vec(&processed.outcome).unwrap().len())
        .sum();
    assert!(kept <= 40 * 1024, "processed ring keeps {kept} bytes");
    drop(state);

    let replay = runtime
        .handle(event(&mounted, 15), &Viewer::anonymous())
        .await
        .unwrap();
    assert_eq!(replay, last);
}

#[tokio::test]
async fn ordinary_events_stay_out_of_the_shared_retired_ring() {
    let runtime = LivecellRuntime::try_new(limits()).unwrap();
    run_events(&runtime, 4).await;
    assert_eq!(runtime.inner.retired.lock().unwrap().iter().count(), 0);
}

#[tokio::test]
async fn the_retired_ring_stays_within_its_byte_budget() {
    let runtime = LivecellRuntime::try_new(limits()).unwrap();
    let (mounted, last) = run_events(&runtime, 16).await;
    let kept = runtime.inner.retired.lock().unwrap().bytes();
    assert!(kept <= 100 * 1024, "retired ring keeps {kept} bytes");

    runtime.drop_page(&mounted.page).await.unwrap();
    let replay = runtime
        .handle(event(&mounted, 15), &Viewer::anonymous())
        .await
        .unwrap();
    assert_eq!(replay, last);
}
