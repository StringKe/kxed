//! 混合模式下 sd loopback 页面经页面句柄调用嵌入 kxed：句柄找到远程快照，伪造、跨窗口复用与页面 cookie 都不成立。

use crate::support::{call, desktop, keychain, remote, Local};
use axum::body::Body;
use axum::http::{Request, StatusCode};
use kxed_core::testing::RunningPluginHarness;
use kxed_tauri::{PageSessions, PAGE_COOKIE};
use serde_json::json;
use std::sync::Arc;
use tower::ServiceExt;

async fn post(
    near: &RunningPluginHarness,
    name: &str,
    cookie: Option<&str>,
) -> (StatusCode, String) {
    let mut request = Request::post(format!("/_rpc/{name}"))
        .header("content-type", "application/json")
        .header("sec-fetch-site", "same-origin");
    if let Some(cookie) = cookie {
        request = request.header("cookie", cookie);
    }
    let response = near
        .http()
        .unwrap()
        .oneshot(request.body(Body::from("null")).unwrap())
        .await
        .unwrap();
    read(response).await
}

async fn socket(near: &RunningPluginHarness, cookie: &str) -> (StatusCode, String) {
    let request = Request::get("/_livecell/whoami")
        .header("cookie", cookie)
        .body(Body::empty())
        .unwrap();
    read(near.websocket().unwrap().oneshot(request).await.unwrap()).await
}

async fn read(response: axum::response::Response) -> (StatusCode, String) {
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

fn handle(value: &str) -> String {
    format!("{PAGE_COOKIE}={value}")
}

async fn signed_in() -> (
    RunningPluginHarness,
    RunningPluginHarness,
    Arc<PageSessions>,
) {
    let (far, address) = remote(true).await;
    let near = Local::mixed(&address).boot().await;
    let desktop = desktop(&near, &keychain());
    call(&desktop, "test.login", json!({ "subject": "ann" }))
        .await
        .unwrap();
    let pages = desktop.pages().expect("the mixed mode has page sessions");
    (far, near, pages)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_sd_page_with_its_handle_runs_local_procedures_as_the_remote_user() {
    let (mut far, mut near, pages) = signed_in().await;
    let page = handle(&pages.issue("sd"));
    assert_eq!(
        post(&near, "test.local.whoami", Some(&page)).await,
        (StatusCode::OK, "\"ann\"".to_owned())
    );
    assert_eq!(
        socket(&near, &page).await,
        (StatusCode::OK, "ann".to_owned()),
        "the WebSocket graph sees the same identity"
    );
    let (status, _) = post(&near, "test.local.whoami", None).await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "without the handle the page is anonymous"
    );
    assert_eq!(post(&near, "test.local.ping", None).await.0, StatusCode::OK);
    near.shutdown().await.unwrap();
    far.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_forged_handle_is_refused() {
    let (mut far, mut near, pages) = signed_in().await;
    pages.issue("sd");
    for forged in [
        "sd.00000000000000000000000000000000",
        "nobody.00000000000000000000000000000000",
        "garbage",
    ] {
        let (status, _) = post(&near, "test.local.ping", Some(&handle(forged))).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{forged}");
        assert_eq!(
            socket(&near, &handle(forged)).await.0,
            StatusCode::UNAUTHORIZED,
            "{forged}"
        );
    }
    near.shutdown().await.unwrap();
    far.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_handle_is_bound_to_the_webview_it_was_issued_for() {
    let (mut far, mut near, pages) = signed_in().await;
    let first = pages.issue("a");
    pages.issue("b");
    let token = first.rsplit_once('.').unwrap().1;
    let (status, _) = post(
        &near,
        "test.local.whoami",
        Some(&handle(&format!("b.{token}"))),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "the handle of webview a does not work as webview b"
    );
    pages.revoke("a");
    let (status, _) = post(&near, "test.local.whoami", Some(&handle(&first))).await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "a closed webview's handle is gone"
    );
    let renewed = pages.issue("b");
    assert_eq!(
        post(&near, "test.local.whoami", Some(&handle(&renewed)))
            .await
            .0,
        StatusCode::OK
    );
    near.shutdown().await.unwrap();
    far.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn subjects_in_page_cookies_are_not_trusted() {
    let (mut far, mut near, pages) = signed_in().await;
    let page = handle(&pages.issue("sd"));
    let mixed = format!("subject=mallory; id=mallory; {page}; tenant=other");
    assert_eq!(
        post(&near, "test.local.whoami", Some(&mixed)).await,
        (StatusCode::OK, "\"ann\"".to_owned())
    );
    let (status, _) = post(
        &near,
        "test.local.whoami",
        Some("subject=mallory; id=mallory"),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    near.shutdown().await.unwrap();
    far.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unauthenticated_or_cross_site_loopback_requests_cannot_borrow_the_keychain_token() {
    let (mut far, mut near, pages) = signed_in().await;
    let (status, _) = post(&near, "test.whoami", None).await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "an unauthenticated loopback caller must not forward with the keychain token"
    );

    let page = handle(&pages.issue("sd"));
    let cross_site = Request::post("/_rpc/test.whoami")
        .header("content-type", "application/json")
        .header("sec-fetch-site", "cross-site")
        .header("cookie", &page)
        .body(Body::from("null"))
        .unwrap();
    let (status, body) = read(near.http().unwrap().oneshot(cross_site).await.unwrap()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body.contains("rpc_cross_site_denied"), "{body}");

    assert_eq!(
        post(&near, "test.whoami", Some(&page)).await,
        (StatusCode::OK, "\"ann\"".to_owned()),
        "the authenticated sd page still forwards remote calls over same-origin"
    );
    near.shutdown().await.unwrap();
    far.shutdown().await.unwrap();
}
