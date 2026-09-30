//! 转发命令遇到已停止收发的 owner：Closed 证明命令没有执行，recovery 开启时与 Draining
//! 同样迁往存活节点重挂；Busy 可能只是 owner 暂时过载，仍回可重试的 503。

use crate::scripted::{plugin, ScriptedMesh, PEER_TAG};
use axum::body::Body;
use axum::http::{header, Request, Response, StatusCode};
use kxed_core::testing::PluginHarness;
use kxed_plugin_livecell::mesh::MeshAskError;
use serde_json::{json, Value};
use tower::ServiceExt;

async fn forward_event(error: MeshAskError) -> (Response<Body>, String) {
    let mut running = PluginHarness::new()
        .state(
            ScriptedMesh::clustered()
                .with_failing_peer(error)
                .installed(),
        )
        .plugin(plugin())
        .boot_http(axum::Router::new(), None)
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
    let response = router.oneshot(request).await.unwrap();
    running.shutdown().await.expect("shutdown livecell");
    (response, page)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_refused_by_a_stopped_owner_remounts_on_a_live_node() {
    let (response, page) = forward_event(MeshAskError::Closed).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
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
