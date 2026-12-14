use super::Uploads;
use axum::body::Body;
use axum::http::{HeaderValue, Request, StatusCode};
use tower::ServiceExt;

#[tokio::test]
async fn short_bodies_and_handler_failures_return_their_pending_ticket() {
    let uploads = Uploads::boot().await;
    assert_ne!(uploads.upload("short.txt", 3, "ab").await, StatusCode::OK);
    assert_ne!(uploads.upload("broken.txt", 3, "abc").await, StatusCode::OK);
    assert_eq!(uploads.upload("ok.txt", 3, "abc").await, StatusCode::OK);
    assert!(uploads.discarded.lock().unwrap().is_empty());
    uploads.shutdown().await;
}

#[tokio::test]
async fn a_request_dropped_while_the_handler_writes_returns_its_pending_ticket() {
    let uploads = Uploads::boot().await;
    let page = uploads.open().await;
    uploads.drop_mid_handler(&page).await;
    assert_eq!(uploads.upload("ok.txt", 3, "abc").await, StatusCode::OK);
    uploads.release.notify_one();
    uploads.discarded_eventually("stored/stall.txt").await;
    uploads.shutdown().await;
}

/// handler 在请求被丢弃后才写完：它写下的对象仍要交回 on_discard，不能成为无人引用的孤儿。
#[tokio::test]
async fn a_file_written_after_its_request_was_dropped_is_handed_back_for_deletion() {
    let uploads = Uploads::boot().await;
    let page = uploads.open().await;
    uploads.drop_mid_handler(&page).await;
    assert!(uploads.discarded.lock().unwrap().is_empty());
    uploads.release.notify_one();
    uploads.discarded_eventually("stored/stall.txt").await;
    let stats = uploads.runtime.metrics_snapshot();
    assert_eq!((stats.upload_handler_ok, stats.upload_discard_ok), (1, 1));
    uploads.shutdown().await;
}

#[tokio::test]
async fn a_file_written_for_a_failed_commit_is_handed_back_for_deletion() {
    let uploads = Uploads::boot().await;
    assert_ne!(uploads.upload("raced.txt", 3, "abc").await, StatusCode::OK);
    uploads.discarded_eventually("stored/raced.txt").await;
    assert_eq!(uploads.upload("ok.txt", 3, "abc").await, StatusCode::OK);
    assert_eq!(
        *uploads.discarded.lock().unwrap(),
        vec!["stored/raced.txt".to_string()]
    );
    uploads.shutdown().await;
}

/// 浏览器只对 `revision_conflict` 换新 revision 重传；handler 之后 page 被替换的 409 重传会重复写入，不能带这个 code。
#[tokio::test]
async fn only_a_stale_revision_conflict_is_marked_for_resending() {
    let uploads = Uploads::boot().await;
    let page = uploads.open().await;
    let mut stale = Uploads::request(&page, "ok.txt", 3, "abc");
    stale
        .headers_mut()
        .insert("x-kxed-revision", HeaderValue::from_static("1"));
    let (status, body) = reply(&uploads, stale).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"], "revision_conflict", "{body}");

    let raced = Uploads::request(&page, "raced.txt", 3, "abc");
    let (status, body) = reply(&uploads, raced).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_ne!(body["error"], "revision_conflict", "{body}");
    uploads.shutdown().await;
}

async fn reply(uploads: &Uploads, request: Request<Body>) -> (StatusCode, serde_json::Value) {
    let response = uploads.router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}
