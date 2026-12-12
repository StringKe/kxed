use super::*;
use serde_json::json;

const WIDE_TEXT_BYTES: usize = 20_000;

struct Wide;

impl LiveComponent for Wide {
    async fn event(
        &mut self,
        _event: ComponentEvent,
        _ctx: &mut EventCtx<'_>,
    ) -> crate::LiveResult {
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_escaped(&"w".repeat(WIDE_TEXT_BYTES));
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
        last_applied_seq: None,
    }
}

async fn run_events(runtime: &LivecellRuntime, rounds: u64) -> (MountedPage, ServerMessage) {
    runtime.page("/wide", || Wide).unwrap();
    drive_page(runtime, rounds).await
}

async fn drive_page(runtime: &LivecellRuntime, rounds: u64) -> (MountedPage, ServerMessage) {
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
    let runtime = LivecellRuntime::with_limits(limits()).unwrap();
    let (mounted, last) = run_events(&runtime, 16).await;
    let state = runtime
        .inner
        .pages
        .read()
        .unwrap()
        .get(&mounted.page)
        .unwrap()
        .clone();
    let state = state.lock().await;
    let kept: usize = state
        .processed
        .iter()
        .map(|processed| {
            serde_json::to_vec(processed.outcome.as_ref())
                .unwrap()
                .len()
        })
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
    let runtime = LivecellRuntime::with_limits(limits()).unwrap();
    run_events(&runtime, 4).await;
    assert_eq!(runtime.inner.retired.lock().unwrap().iter().count(), 0);
}

#[tokio::test]
async fn the_retired_ring_stays_within_its_byte_budget() {
    let runtime = LivecellRuntime::with_limits(limits()).unwrap();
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

#[tokio::test]
async fn retiring_busy_pages_keeps_an_earlier_navigation_replayable() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        max_retired_events: 8,
        ..LivecellLimits::default()
    })
    .unwrap();
    runtime.page("/wide", || Wide).unwrap();
    let viewer = Viewer::anonymous();
    let origin = runtime.mount("/wide", None, viewer.clone()).await.unwrap();
    let navigate = ClientMessage {
        event_id: "navigate".to_string(),
        kind: ClientKind::Navigate,
        target: "/wide".to_string(),
        calls: Vec::new(),
        ..event(&origin, origin.revision)
    };
    let navigated = runtime.handle(navigate.clone(), &viewer).await.unwrap();

    for _ in 0..3 {
        let (busy, _) = drive_page(&runtime, 6).await;
        runtime.drop_page(&busy.page).await.unwrap();
    }
    assert_eq!(runtime.handle(navigate, &viewer).await.unwrap(), navigated);
}

#[tokio::test]
async fn encoded_responses_share_the_dedup_entry_and_match_a_fresh_encoding() {
    let runtime = LivecellRuntime::with_limits(limits()).unwrap();
    runtime.page("/wide", || Wide).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/wide", None, viewer.clone()).await.unwrap();
    let first = runtime
        .handle_encoded(event(&mounted, 0), &viewer)
        .await
        .unwrap();
    assert_eq!(first.response.error, None);
    assert_eq!(
        first.bytes,
        runtime.encode_response(&first.response).unwrap()
    );
    let state = runtime
        .inner
        .pages
        .read()
        .unwrap()
        .get(&mounted.page)
        .unwrap()
        .clone();
    let state = state.lock().await;
    let kept = state.processed.get("wide-0").unwrap();
    assert!(Arc::ptr_eq(&kept.outcome, &first.response));
    drop(state);

    let replay = runtime
        .handle_encoded(event(&mounted, 0), &viewer)
        .await
        .unwrap();
    assert_eq!(replay.bytes, first.bytes);
    let plain = runtime.handle(event(&mounted, 0), &viewer).await.unwrap();
    assert_eq!(plain, *first.response);

    runtime.drop_page(&mounted.page).await.unwrap();
    let retired = runtime
        .handle_encoded(event(&mounted, 0), &viewer)
        .await
        .unwrap();
    assert_eq!(retired.bytes, first.bytes);
}

#[tokio::test]
async fn a_decoded_command_charges_its_wire_length_to_the_dedup_ring() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits::default()).unwrap();
    runtime.page("/wide", || Wide).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/wide", None, viewer.clone()).await.unwrap();
    let built = event(&mounted, 0);
    let compact = serde_json::to_vec(&built).unwrap();
    assert_eq!(
        runtime.check_command(built.clone()).unwrap().bytes(),
        compact.len()
    );
    let mut padded = compact.clone();
    padded.extend_from_slice(b"      ");
    let decoded = runtime.decode_command(&padded).unwrap();
    assert_eq!((decoded.bytes(), &*decoded), (padded.len(), &built));

    let handled = runtime.handle_decoded(decoded, &viewer).await.unwrap();
    assert_eq!(handled.response.error, None);
    let cell = runtime.inner.pages.read().unwrap()[&mounted.page].clone();
    let state = cell.lock().await;
    assert_eq!(
        state.processed.bytes(),
        padded.len() + handled.bytes.len(),
        "the ring charges the decoded length and the one response encoding"
    );
    drop(state);
    let replay = runtime.handle_encoded(built, &viewer).await.unwrap();
    assert_eq!(replay.bytes, handled.bytes);
}

#[test]
fn the_replay_index_follows_eviction_and_overwrites() {
    let mut ring = crate::runtime::replay::ReplayRing::<String, u32>::default();
    for value in 0..4 {
        ring.push(format!("e{value}"), value, 1, 3, usize::MAX);
    }
    assert_eq!(ring.get("e0"), None);
    assert_eq!(ring.get("e3"), Some(&3));
    ring.push("e2".to_string(), 20, 1, 3, usize::MAX);
    assert_eq!(ring.get("e2"), Some(&20));
    ring.push("e5".to_string(), 5, 1, 3, usize::MAX);
    assert_eq!(ring.get("e2"), Some(&20));
    ring.expire_while(|value| *value != 20);
    assert_eq!(ring.get("e3"), None);
    assert_eq!(ring.get("e2"), Some(&20));
    assert_eq!(ring.take_latest(), Some(("e5".to_string(), 1, 5)));
    assert_eq!(ring.get("e2"), None);
}
