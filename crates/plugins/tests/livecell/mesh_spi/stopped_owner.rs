//! 转发遇到已停止收发的 owner：Closed 证明请求没有执行，命令在 recovery 开启时与 Draining 同样迁往存活节点重挂，首屏回落本机渲染；Busy 可能只是 owner 暂时过载，仍回可重试的 503。
//! Timeout 时重挂可能已在 owner 完成，回可重试的 503，不在本机分叉 session。

use crate::scripted::{PEER_TAG, ScriptedMesh, plugin};
use kxed_core::http::body::Body;
use kxed_core::http::{Request, Response, StatusCode, header};
use kxed_core::testing::PluginHarness;
use kxed_plugins::livecell::LivecellForward;
use kxed_plugins::livecell::mesh::MeshAskError;
use serde_json::{Value, json};

async fn forward_event(error: MeshAskError) -> (Response<Body>, String) {
    let mut running = PluginHarness::new()
        .state(
            ScriptedMesh::clustered()
                .with_failing_peer(error)
                .installed(),
        )
        .plugin(plugin())
        .boot_http(kxed_core::http::Router::new(), None)
        .await
        .expect("boot livecell with http");
    let router = running.http().expect("http router");
    let page = format!(
        "{}{}",
        const_hex::encode(PEER_TAG),
        "0123456789abcdef".repeat(2)
    );
    let event = json!({"version": 1, "connection": "c", "page": page, "csrf": "x",
                       "revision": 3, "event_id": "save-1", "kind": "event", "target": "save",
                       "payload": {}, "updates": [], "calls": [{"method": "save", "params": []}]});
    let request = Request::post("/_livecell")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(event.to_string()))
        .unwrap();
    let response = router.call_oneshot(request).await;
    running.shutdown().await.expect("shutdown livecell");
    (response, page)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_refused_by_a_stopped_owner_remounts_on_a_live_node() {
    let (response, page) = forward_event(MeshAskError::Closed).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = kxed_core::http::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["page"], json!(page));
    assert_eq!(body["event_id"], json!("save-1"));
    assert_eq!(
        body["effects"],
        json!([{"kind": "remount", "reason": "unavailable"}])
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_busy_owner_still_answers_a_retryable_503() {
    let (response, _) = forward_event(MeshAskError::Busy).await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(response.headers().contains_key(header::RETRY_AFTER));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_remount_with_an_unknown_forward_outcome_does_not_fork_the_session() {
    let livecell = plugin();
    let runtime = livecell.runtime();
    let mut running = PluginHarness::new()
        .state(
            ScriptedMesh::clustered()
                .with_failing_peer(MeshAskError::Timeout)
                .installed(),
        )
        .plugin(livecell)
        .boot_http(kxed_core::http::Router::new(), None)
        .await
        .expect("boot livecell with http");
    let router = running.http().expect("http router");
    let forward = running.require_state::<LivecellForward>().unwrap();
    let foreign = format!(
        "{}{}",
        const_hex::encode(PEER_TAG),
        "0123456789abcdef".repeat(2)
    );
    let remount = json!({"version": 1, "connection": "c", "page": foreign, "csrf": "x",
                         "revision": 3, "event_id": "remount-1", "kind": "remount", "target": "/probe",
                         "payload": {}, "updates": [], "calls": []});
    let pages = runtime.metrics_snapshot().pages;
    let request = Request::post("/_livecell")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::COOKIE, format!("kxed_livecell_session={foreign}"))
        .body(Body::from(remount.to_string()))
        .unwrap();
    let response = router.call_oneshot(request).await;
    let after = runtime.metrics_snapshot().pages;
    let metrics = forward.render_metrics();
    running.shutdown().await.expect("shutdown livecell");

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(response.headers().contains_key(header::RETRY_AFTER));
    assert!(!response.headers().contains_key(header::SET_COOKIE));
    assert_eq!(after, pages);
    assert!(
        metrics.contains("kxed_livecell_remount_total{outcome=\"session_forked\"} 0"),
        "{metrics}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_first_screen_refused_by_a_stopped_owner_renders_locally() {
    let livecell = plugin();
    let runtime = livecell.runtime();
    let mut running = PluginHarness::new()
        .state(
            ScriptedMesh::clustered()
                .with_failing_peer(MeshAskError::Closed)
                .installed(),
        )
        .plugin(livecell)
        .boot_http(kxed_core::http::Router::new(), None)
        .await
        .expect("boot livecell with http");
    let router = running.http().expect("http router");
    let foreign = format!(
        "{}{}",
        const_hex::encode(PEER_TAG),
        "0123456789abcdef".repeat(2)
    );
    let request = Request::get("/probe")
        .header(header::COOKIE, format!("kxed_livecell_session={foreign}"))
        .body(Body::empty())
        .unwrap();
    let response = router.call_oneshot(request).await;
    let pages = runtime.metrics_snapshot().pages;
    running.shutdown().await.expect("shutdown livecell");

    assert_eq!(response.status(), StatusCode::OK);
    let cookie = response
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|value| value.to_str().ok())
        .expect("a fresh local session cookie")
        .to_string();
    assert!(cookie.starts_with("kxed_livecell_session="), "{cookie}");
    assert!(!cookie.contains(&foreign), "{cookie}");
    let body = kxed_core::http::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let body = String::from_utf8(body.to_vec()).unwrap();
    assert!(body.contains("mesh-spi-probe"), "{body}");
    assert_eq!(pages, 1);
}
