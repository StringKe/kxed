use super::*;
use crate::livecell::socket::ForwardSlot;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use futures_util::StreamExt;
use kxed_core::auth::IdentityRevalidation;
use kxed_core::plugin::AppState;
use kxed_core::{GuardName, Identity, RequestContext};
use kxed_livecell::{Html, LiveComponent, LiveResult, MountCtx, MountedPage, RenderCtx, Viewer};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;

const SSE_WAIT_LIMIT: Duration = Duration::from_secs(2);

struct SubscribedPage {
    topic: &'static str,
}

impl LiveComponent for SubscribedPage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        ctx.subscribe(self.topic);
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> Html {
        Html::text(self.topic)
    }
}

fn test_runtime() -> Arc<LivecellRuntime> {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/a", || SubscribedPage { topic: "topic:a" })
        .unwrap();
    runtime
        .page("/b", || SubscribedPage { topic: "topic:b" })
        .unwrap();
    Arc::new(runtime)
}

fn test_router(runtime: Arc<LivecellRuntime>, heartbeat: Duration) -> Router {
    routes_with_heartbeat(
        Router::new(),
        "/_livecell",
        runtime,
        Arc::new(ForwardSlot::new()),
        heartbeat,
    )
}

fn anonymous_ctx() -> RequestContext {
    RequestContext::new("sse-test", AppState::default())
}

fn stream_request(
    mounted: &MountedPage,
    ctx: RequestContext,
    extra: &[(&str, &str)],
) -> Request<Body> {
    let mut builder = Request::builder()
        .method("GET")
        .uri("/_livecell/stream")
        .header(HEADER_PAGE, &mounted.page)
        .header(HEADER_CONNECTION, &mounted.connection)
        .header(HEADER_CSRF, &mounted.csrf)
        .header(HEADER_REVISION, mounted.revision.to_string());
    if let Some(guard) = &mounted.guard {
        builder = builder.header(HEADER_GUARD, guard);
    }
    for (name, value) in extra {
        builder = builder.header(*name, *value);
    }
    let mut request = builder.body(Body::empty()).unwrap();
    request.extensions_mut().insert(ctx);
    request
}

async fn next_chunk_text(body: Body) -> Option<String> {
    let mut stream = body.into_data_stream();
    let frame = tokio::time::timeout(SSE_WAIT_LIMIT, stream.next())
        .await
        .expect("sse chunk timeout")?;
    let bytes = frame.expect("sse chunk ok");
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

async fn read_until(
    stream: &mut (impl futures_util::Stream<Item = Result<bytes::Bytes, axum::Error>> + Unpin),
    needle: &str,
) -> String {
    let mut collected = String::new();
    let deadline = tokio::time::Instant::now() + SSE_WAIT_LIMIT;
    while !collected.contains(needle) {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let chunk = tokio::time::timeout(remaining, stream.next())
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for {needle:?}; got:\n{collected}"))
            .unwrap_or_else(|| panic!("stream ended before {needle:?}; got:\n{collected}"))
            .expect("chunk ok");
        collected.push_str(&String::from_utf8_lossy(&chunk));
    }
    collected
}

#[tokio::test]
async fn sse_response_sets_anti_buffering_headers_and_emits_events_and_heartbeat() {
    let response = sse_response_with_heartbeat(Duration::from_millis(25), |writer| async move {
        writer.send_data("line1\nline2").await.unwrap();
        writer
            .send_json(Some("token"), &json!({ "text": "hello" }))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
    });
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "text/event-stream; charset=utf-8"
    );
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "no-cache, no-transform"
    );
    assert_eq!(response.headers()["x-accel-buffering"], "no");

    let mut stream = response.into_body().into_data_stream();
    let all = read_until(&mut stream, ": ping\n\n").await;
    assert!(all.contains("data: line1\ndata: line2\n\n"), "{all}");
    assert!(
        all.contains("event: token\ndata: {\"text\":\"hello\"}\n\n"),
        "{all}"
    );
}

#[tokio::test]
async fn livecell_stream_emits_initial_frame_push_and_heartbeat() {
    let runtime = test_runtime();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/a", None, viewer.clone()).await.unwrap();
    let app = test_router(runtime.clone(), Duration::from_millis(30));

    let response = app
        .oneshot(stream_request(&mounted, anonymous_ctx(), &[]))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "text/event-stream; charset=utf-8"
    );
    assert_eq!(response.headers()["x-accel-buffering"], "no");
    assert!(response.headers().contains_key(HEADER_STREAM_ID));

    let mut stream = response.into_body().into_data_stream();
    let initial = read_until(&mut stream, &mounted.page).await;
    assert!(initial.contains("data: {"), "{initial}");

    runtime
        .realtime("topic:a", "region", Html::text("pushed-1"))
        .await
        .unwrap();
    let pushed = read_until(&mut stream, "pushed-1").await;
    assert!(pushed.contains("id: 1\n"), "{pushed}");
    let ping = read_until(&mut stream, ": ping\n\n").await;
    assert!(ping.contains(": ping\n\n"), "{ping}");
}

#[tokio::test]
async fn livecell_stream_replays_last_event_id_and_emits_lagged_on_overflow() {
    let runtime = test_runtime();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/a", None, viewer.clone()).await.unwrap();

    runtime
        .realtime("topic:a", "region", Html::text("m1"))
        .await
        .unwrap();
    runtime
        .realtime("topic:a", "region", Html::text("m2"))
        .await
        .unwrap();
    runtime
        .realtime("topic:a", "region", Html::text("m3"))
        .await
        .unwrap();

    let app = test_router(runtime.clone(), Duration::from_secs(15));
    let response = app
        .clone()
        .oneshot(stream_request(
            &mounted,
            anonymous_ctx(),
            &[(HEADER_LAST_EVENT_ID, "1")],
        ))
        .await
        .unwrap();
    let mut stream = response.into_body().into_data_stream();
    let replayed = read_until(&mut stream, "m3").await;
    assert!(!replayed.contains("m1"), "{replayed}");
    assert!(replayed.contains("id: 2\n"), "{replayed}");
    assert!(replayed.contains("m2"), "{replayed}");
    assert!(replayed.contains("id: 3\n"), "{replayed}");
    drop(stream);

    for idx in 0..70 {
        let label = format!("burst-{idx}");
        runtime
            .realtime("topic:a", "region", Html::text(&label))
            .await
            .unwrap();
    }
    let response = app
        .oneshot(stream_request(
            &mounted,
            anonymous_ctx(),
            &[(HEADER_LAST_EVENT_ID, "1")],
        ))
        .await
        .unwrap();
    let mut stream = response.into_body().into_data_stream();
    let lagged = read_until(&mut stream, "topic_lagged").await;
    assert!(lagged.contains("topic_lagged"), "{lagged}");
}

#[tokio::test]
async fn livecell_stream_emits_unauthorized_and_closes_when_session_revoked() {
    let runtime = Arc::new(
        LivecellRuntime::with_limits(kxed_livecell::LivecellLimits {
            connection_idle_timeout: Duration::from_millis(60),
            ..kxed_livecell::LivecellLimits::default()
        })
        .unwrap(),
    );
    runtime
        .page("/a", || SubscribedPage { topic: "topic:a" })
        .unwrap();
    let valid = Arc::new(AtomicBool::new(true));
    let state = AppState::default();
    let check = Arc::clone(&valid);
    state
        .insert(
            "test",
            IdentityRevalidation::new(move |_, _| {
                let ok = check.load(Ordering::SeqCst);
                async move { Some(ok) }
            }),
        )
        .unwrap();
    let request_ctx = RequestContext::new("sse-auth", state);
    let identity = Identity::new(GuardName::new("user").unwrap(), "alice", "session")
        .unwrap()
        .with_auth_session("sess-1")
        .unwrap();
    request_ctx.set_identity(Arc::new(identity)).unwrap();

    let viewer = Viewer::authenticated("alice")
        .with_guard("user")
        .with_auth_session("sess-1");
    let mounted = runtime.mount("/a", None, viewer).await.unwrap();
    let app = test_router(runtime.clone(), Duration::from_secs(15));

    let response = app
        .oneshot(stream_request(&mounted, request_ctx, &[]))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let mut stream = response.into_body().into_data_stream();
    let _ = read_until(&mut stream, &mounted.page).await;

    valid.store(false, Ordering::SeqCst);
    let revoked = read_until(&mut stream, "event: kxed.unauthorized").await;
    assert!(revoked.contains("event: kxed.unauthorized"), "{revoked}");
    let next = tokio::time::timeout(SSE_WAIT_LIMIT, stream.next())
        .await
        .expect("stream should close after unauthorized");
    assert!(next.is_none(), "expected stream close after unauthorized");
}

#[tokio::test]
async fn livecell_stream_supports_same_node_hot_rebind() {
    let runtime = test_runtime();
    let viewer = Viewer::anonymous();
    let page_a = runtime.mount("/a", None, viewer.clone()).await.unwrap();
    let page_b = runtime
        .mount("/b", Some(&page_a.session), viewer)
        .await
        .unwrap();
    let app = test_router(runtime.clone(), Duration::from_secs(15));

    let response = app
        .clone()
        .oneshot(stream_request(&page_a, anonymous_ctx(), &[]))
        .await
        .unwrap();
    let stream_id = response.headers()[HEADER_STREAM_ID]
        .to_str()
        .unwrap()
        .to_owned();
    let mut stream = response.into_body().into_data_stream();
    let _ = read_until(&mut stream, &page_a.page).await;

    let mut rebind_req = Request::builder()
        .method("POST")
        .uri("/_livecell/stream/rebind")
        .header(HEADER_STREAM_ID, &stream_id)
        .header(HEADER_PAGE, &page_b.page)
        .header(HEADER_CONNECTION, &page_b.connection)
        .header(HEADER_CSRF, &page_b.csrf)
        .header(HEADER_REVISION, page_b.revision.to_string())
        .body(Body::empty())
        .unwrap();
    rebind_req.extensions_mut().insert(anonymous_ctx());
    let rebind_res = app.oneshot(rebind_req).await.unwrap();
    assert_eq!(rebind_res.status(), StatusCode::OK);

    let bound = read_until(&mut stream, &page_b.page).await;
    assert!(bound.contains(&page_b.page), "{bound}");

    runtime
        .realtime("topic:b", "region", Html::text("after-rebind"))
        .await
        .unwrap();
    let pushed = read_until(&mut stream, "after-rebind").await;
    assert!(pushed.contains("after-rebind"), "{pushed}");
}

#[tokio::test]
async fn livecell_stream_rejects_missing_headers_and_answers_probe() {
    let runtime = test_runtime();
    let app = test_router(runtime, Duration::from_secs(15));

    let mut missing = Request::builder()
        .method("GET")
        .uri("/_livecell/stream?page=leak&csrf=leak")
        .body(Body::empty())
        .unwrap();
    missing.extensions_mut().insert(anonymous_ctx());
    let resp = app.clone().oneshot(missing).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

    let mut probe = Request::builder()
        .method("GET")
        .uri("/_livecell/stream")
        .header(HEADER_PROBE, "1")
        .body(Body::empty())
        .unwrap();
    probe.extensions_mut().insert(anonymous_ctx());
    let probe_resp = app.oneshot(probe).await.unwrap();
    assert_eq!(probe_resp.status(), StatusCode::OK);
    assert_eq!(
        probe_resp.headers()[header::CONTENT_TYPE],
        "text/event-stream; charset=utf-8"
    );
    assert_eq!(probe_resp.headers()["x-accel-buffering"], "no");
    let first = next_chunk_text(probe_resp.into_body()).await.unwrap();
    assert_eq!(first, ": ping\n\n");
}
