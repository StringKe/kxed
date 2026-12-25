//! 首屏文档生成失败时，已挂载的 page 必须立即回收：浏览器与接入节点都拿不到 page token，留到过期才回收会让重复刷新占满 `max_pages`。

use crate::recovery::{PEER, ask};
use crate::scripted::{ScriptedMesh, plugin};
use kxed_core::http::body::Body;
use kxed_core::http::{Request, StatusCode};
use kxed_core::testing::PluginHarness;
use kxed_livecell::Layout;
use kxed_plugins::livecell::LivecellInbound;
use serde_json::{Value, json};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_first_document_that_fails_to_render_releases_the_mounted_page() {
    let livecell = plugin()
        .with_layout(Layout::new().with_body(|body| body.retain(|slot| slot.name != "main")));
    let runtime = livecell.runtime();
    let mut running = PluginHarness::new()
        .state(ScriptedMesh::clustered().installed())
        .plugin(livecell)
        .boot_http(kxed_core::http::Router::new(), None)
        .await
        .expect("boot livecell with http");
    let router = running.http().expect("http router");
    let inbound = running.require_state::<LivecellInbound>().unwrap();

    let response = router
        .call_oneshot(Request::get("/probe").body(Body::empty()).unwrap())
        .await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = kxed_core::http::body::to_bytes(response.into_body(), 4096)
        .await
        .unwrap();
    let body: Value = serde_json::from_slice(&body).expect("JSON error body");
    assert_eq!(
        body,
        json!({"error": "app_error", "message": "livecell document render failed", "status": 500})
    );
    assert_eq!(
        runtime.metrics_snapshot().pages,
        0,
        "local first render leaked a page"
    );

    let render = json!({"path": "/probe", "query": null, "session": null});
    let reply = ask(&inbound, PEER, "Render", 0, render).await;
    assert_eq!(reply["Inline"]["http_status"], 500, "{reply}");
    assert_eq!(
        runtime.metrics_snapshot().pages,
        0,
        "owner first render leaked a page"
    );
    running.shutdown().await.expect("shutdown livecell");
}
