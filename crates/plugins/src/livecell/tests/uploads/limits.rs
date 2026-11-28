use super::Uploads;
use crate::livecell::LivecellPlugin;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use kxed_core::testing::PluginHarness;
use kxed_livecell::{LivecellLimits, PROTOCOL_VERSION};
use serde_json::json;
use std::time::Duration;
use tower::ServiceExt;

/// 字节预算在读 body 之前判定；请求断开后仍在写入的 handler 继续占着它的字节。
/// 每条上传至少按 min(4096, max_upload_bytes) 计费，申报 3 字节在这里扣 4。
#[tokio::test]
async fn an_upload_beyond_the_in_flight_byte_budget_is_refused_before_its_body_is_read() {
    let uploads = Uploads::boot_with(LivecellLimits {
        max_upload_bytes: 4,
        max_in_flight_upload_bytes: 4,
        ..LivecellLimits::default()
    })
    .await;
    let page = uploads.open().await;
    uploads.drop_mid_handler(&page).await;
    assert_eq!(uploads.runtime.metrics_snapshot().upload_in_flight_bytes, 4);

    let page = uploads.open().await;
    let refused = uploads
        .router
        .clone()
        .oneshot(Uploads::request(&page, "ok.txt", 3, "abc"))
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(refused.headers().contains_key(header::RETRY_AFTER));
    let snapshot = uploads.runtime.metrics_snapshot();
    assert_eq!(snapshot.upload_budget_reject_total, 1);

    uploads.release.notify_one();
    uploads.discarded_eventually("stored/stall.txt").await;
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    while uploads.runtime.metrics_snapshot().upload_in_flight_bytes != 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "budget never returned"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(uploads.upload("ok.txt", 3, "abc").await, StatusCode::OK);
    uploads.shutdown().await;
}

/// 上传在途名额加收尾名额超过 plugin task group 的一半时 build 期拒绝，命令不会被上传挤占。
#[tokio::test]
async fn too_many_in_flight_uploads_fail_the_build() {
    let limits = LivecellLimits {
        max_in_flight_uploads: 257,
        ..LivecellLimits::default()
    };
    let livecell = LivecellPlugin::with_limits(limits).unwrap();
    let booted = PluginHarness::new()
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await;
    let error = format!("{:?}", booted.err().expect("the build must fail closed"));
    assert!(error.contains("max_in_flight_uploads"), "{error}");
}

/// handler 声明存储暂时满载：浏览器得到可重试的 503，不计入 handler 失败。
#[tokio::test]
async fn a_busy_upload_handler_answers_a_retryable_503() {
    let uploads = Uploads::boot().await;
    let page = uploads.open().await;
    let busy = uploads
        .router
        .clone()
        .oneshot(Uploads::request(&page, "busy.txt", 3, "abc"))
        .await
        .unwrap();
    assert_eq!(busy.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(busy.headers().contains_key(header::RETRY_AFTER));
    let stats = uploads.runtime.metrics_snapshot();
    assert_eq!(stats.upload_handler_failed, 0);
    assert_eq!(stats.upload_handler_unavailable, 1);
    assert_eq!(uploads.upload("ok.txt", 3, "abc").await, StatusCode::OK);
    uploads.shutdown().await;
}

/// 存储挂起时卡住的 handler 只占上传自己的在途名额：后续上传回 503，命令照常执行。
#[tokio::test]
async fn a_stalled_upload_handler_leaves_commands_running() {
    let uploads = Uploads::boot_with(LivecellLimits {
        max_in_flight_uploads: 1,
        ..LivecellLimits::default()
    })
    .await;
    let page = uploads.open().await;
    uploads.drop_mid_handler(&page).await;

    let refused = uploads
        .router
        .clone()
        .oneshot(Uploads::request(&page, "ok.txt", 3, "abc"))
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(refused.headers().contains_key(header::RETRY_AFTER));
    let snapshot = uploads.runtime.metrics_snapshot();
    assert_eq!(snapshot.upload_budget_reject_total, 1);

    let event = json!({
        "version": PROTOCOL_VERSION, "connection": page[1], "page": page[0], "csrf": page[2],
        "revision": 0, "event_id": "while-stalled", "kind": "event", "target": "save",
        "calls": [{"method": "save"}],
    });
    let command = Request::post("/_livecell")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(event.to_string()))
        .unwrap();
    let response = uploads.router.clone().oneshot(command).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let snapshot = uploads.runtime.metrics_snapshot();
    assert_eq!(snapshot.command_busy_reject_total, 0);

    uploads.release.notify_one();
    uploads.discarded_eventually("stored/stall.txt").await;
    uploads.shutdown().await;
}
