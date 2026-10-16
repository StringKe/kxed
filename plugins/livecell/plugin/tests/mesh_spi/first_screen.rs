//! forward 开启时本机首屏的来源准入：不带 cookie 或 cookie 落入 Gone/Unsettled 的首屏
//! 在本机建 page，同样要在 mount 之前经接入节点的准入闸。

use crate::scripted::{plugin, ScriptedMesh};
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use kxed_core::testing::PluginHarness;
use kxed_plugin_livecell::LivecellForward;
use serde_json::json;
use tower::ServiceExt;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn local_first_screens_are_rate_limited_per_source_with_forward_on() {
    let livecell = plugin();
    let runtime = livecell.runtime();
    let mut running = PluginHarness::new()
        .state(ScriptedMesh::clustered().installed())
        .config_override("livecell.forward.source_requests_per_second", json!(1))
        .plugin(livecell)
        .boot_http(axum::Router::new(), None)
        .await
        .expect("boot livecell with http");
    running
        .require_state::<LivecellForward>()
        .expect("the clustered mesh turns forward on");
    let router = running.http().expect("http router");

    let mut statuses = Vec::new();
    let mut retry_after = None;
    for cookie in [
        None,
        Some("kxed_livecell_session=ffffffffffffffff00000000000000000000000000000000"),
        None,
    ] {
        let mut request = Request::get("/probe");
        if let Some(cookie) = cookie {
            request = request.header(header::COOKIE, cookie);
        }
        let response = router
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        statuses.push(response.status());
        retry_after = response.headers().get(header::RETRY_AFTER).cloned();
    }
    // burst = 2 × source_requests_per_second：第三个本机首屏在 mount 之前被拒，不占 page 名额。
    assert_eq!(
        statuses,
        [
            StatusCode::OK,
            StatusCode::OK,
            StatusCode::TOO_MANY_REQUESTS
        ]
    );
    assert!(retry_after.is_some());
    assert_eq!(runtime.metrics_snapshot().pages, 2);
    running.shutdown().await.expect("shutdown livecell");
}
