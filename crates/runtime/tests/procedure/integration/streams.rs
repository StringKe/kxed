//! 流式 procedure 的 SSE 帧：`item` 逐个到达，流正常结束发 `done`，流内失败发 `error` 并直接结束连接。

use crate::support::{as_user, boot, post, sse_frames};
use http_body_util::BodyExt;
use kxed_core::testing::EVENT_LIMIT;

#[tokio::test]
async fn a_subscription_streams_items_and_finishes_with_done() {
    let mut running = boot(1, 1).await;
    let http = as_user(running.http().unwrap(), running.app_state(), "ann");
    let (status, headers, body) = post(&http, "test.ticks", &[], "null").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(headers["content-type"], "text/event-stream");
    assert_eq!(
        headers["x-kxed-kind"], "subscription",
        "the page script decides whether to call again from it"
    );

    let frames = sse_frames(&body);
    let kinds: Vec<&str> = frames.iter().map(|(kind, _)| kind.as_str()).collect();
    assert_eq!(kinds, ["item", "item", "item", "done"]);
    assert_eq!(frames[3].1, r#"{"kind":"done"}"#);
    for (_, data) in &frames[..3] {
        let frame: serde_json::Value = serde_json::from_str(data).unwrap();
        assert_eq!(frame["kind"], "item");
        assert!(frame["payload"]["n"].is_u64());
    }
    running.shutdown().await.unwrap();
}

/// drain 时还没结束的订阅收到一帧 `error`（`unavailable`）后关闭，没有 `done`。
#[tokio::test]
async fn drain_ends_an_open_subscription_with_an_unavailable_frame() {
    let drain = kxed_core::HttpDrainSignal::default();
    let mut running = kxed_core::testing::PluginHarness::new()
        .state(drain.clone())
        .plugin(kxed_runtime::procedure::ProcedurePlugin::new())
        .boot_http(axum::Router::new(), None)
        .await
        .unwrap();
    let http = as_user(running.http().unwrap(), running.app_state(), "ann");
    let request = axum::http::Request::post("/_rpc/test.forever")
        .header("content-type", "application/json")
        .body(axum::body::Body::from("null"))
        .unwrap();
    let response = tower::ServiceExt::oneshot(http, request).await.unwrap();
    assert_eq!(response.status(), 200);
    drain.0.cancel();
    let body = tokio::time::timeout(EVENT_LIMIT, response.into_body().collect())
        .await
        .expect("the stream closes in time")
        .unwrap()
        .to_bytes();
    let frames = sse_frames(std::str::from_utf8(&body).unwrap());
    let kinds: Vec<&str> = frames.iter().map(|(kind, _)| kind.as_str()).collect();
    assert_eq!(kinds, ["error"]);
    let frame: serde_json::Value = serde_json::from_str(&frames[0].1).unwrap();
    assert_eq!(frame["payload"]["error"], "unavailable");
    running.shutdown().await.unwrap();
}

/// 断线不重调：一次调用只推进一次计数，重连是新调用。
#[tokio::test]
async fn a_dropped_stream_does_not_rerun_the_body() {
    let mut running = boot(1, 1).await;
    let http = as_user(running.http().unwrap(), running.app_state(), "ann");
    let before = crate::dropped_calls();

    let request = axum::http::Request::post("/_rpc/test.dropped")
        .header("content-type", "application/json")
        .body(axum::body::Body::from("null"))
        .unwrap();
    let response = tower::ServiceExt::oneshot(http.clone(), request)
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let mut body = response.into_body();
    // 只读第一帧就断开。
    let first = body.frame().await.unwrap().unwrap();
    assert!(first.into_data().is_ok());
    drop(body);

    assert_eq!(
        crate::dropped_calls(),
        before + 1,
        "the body ran exactly once"
    );
    running.shutdown().await.unwrap();
}
