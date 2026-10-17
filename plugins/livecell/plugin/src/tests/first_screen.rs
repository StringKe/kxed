//! forward 关闭时首屏 mount 与重挂的来源准入，以及首屏失败按请求方给结果页或 JSON。

use crate::LivecellPlugin;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use kxed_core::testing::PluginHarness;
use kxed_livecell::{
    ComponentEvent, EventCtx, Html, LiveComponent, LiveError, LiveResult, MountCtx, RenderCtx,
};
use serde_json::json;
use tower::ServiceExt;

struct Plain;

impl LiveComponent for Plain {
    async fn event(&mut self, _event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, _: RenderCtx<'_>) -> Html {
        Html::text("plain")
    }
}

#[tokio::test]
async fn cookieless_first_screens_are_rate_limited_per_source_without_forward() {
    let livecell = LivecellPlugin::new();
    let runtime = livecell.runtime();
    runtime.page("/p", || Plain).unwrap();
    let mut running = PluginHarness::new()
        .config_override("livecell.forward.enabled", json!("false"))
        .config_override("livecell.forward.source_requests_per_second", json!(1))
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();

    let mut statuses = Vec::new();
    let mut retry_after = None;
    for _ in 0..3 {
        let response = router
            .clone()
            .oneshot(Request::get("/p").body(Body::empty()).unwrap())
            .await
            .unwrap();
        statuses.push(response.status());
        retry_after = response.headers().get(header::RETRY_AFTER).cloned();
    }
    // burst = 2 × source_requests_per_second：第三个不带 cookie 的首屏在 mount 之前被拒，不占 page 名额。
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
    running.shutdown().await.unwrap();
}

struct Denied;

impl LiveComponent for Denied {
    async fn mount(&mut self, _ctx: &mut MountCtx<'_>) -> LiveResult {
        Err(LiveError::forbidden("no access to this panel"))
    }

    async fn event(&mut self, _event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, _: RenderCtx<'_>) -> Html {
        Html::text("unreachable")
    }
}

async fn open_denied(accept: Option<&str>) -> (StatusCode, String, String) {
    let livecell = LivecellPlugin::new();
    livecell.runtime().page("/denied", || Denied).unwrap();
    let mut running = PluginHarness::new()
        .config_override("livecell.forward.enabled", json!("false"))
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let mut request = Request::get("/denied");
    if let Some(accept) = accept {
        request = request.header(header::ACCEPT, accept);
    }
    let response = running
        .http()
        .unwrap()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let content_type = response.headers()[header::CONTENT_TYPE]
        .to_str()
        .unwrap()
        .to_string();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    running.shutdown().await.unwrap();
    (
        status,
        content_type,
        String::from_utf8(body.to_vec()).unwrap(),
    )
}

#[tokio::test]
async fn a_browser_opening_a_denied_page_gets_a_result_page_with_the_same_status() {
    let accept = "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8";
    let (status, content_type, body) = open_denied(Some(accept)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(content_type.starts_with("text/html"), "{content_type}");
    assert!(body.contains(">Access denied</h1>"), "{body}");
    assert!(body.contains("no access to this panel"), "{body}");
    assert!(body.contains(r#"href="/""#), "{body}");
    // 结果页读同一份 token 与按钮样式；没有 Fly 账户路由时不给换租户的出口。
    assert!(body.contains("--kxed-"), "{body}");
    assert!(body.contains("kxed-button"), "{body}");
    assert!(!body.contains(r#"href="/account"#), "{body}");
}

#[tokio::test]
async fn scripts_opening_a_denied_page_keep_the_json_error_contract() {
    let (status, content_type, body) = open_denied(None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(
        content_type.starts_with("application/json"),
        "{content_type}"
    );
    let body: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(body["code"], "component_forbidden");
    assert_eq!(body["error"], "no access to this panel");
}

#[tokio::test]
async fn cookieless_remounts_are_rate_limited_per_source_without_forward() {
    let livecell = LivecellPlugin::new();
    let runtime = livecell.runtime();
    runtime.page("/p", || Plain).unwrap();
    let mut running = PluginHarness::new()
        .config_override("livecell.forward.enabled", json!("false"))
        .config_override("livecell.forward.source_requests_per_second", json!(1))
        .config_override("livecell.recovery", json!("true"))
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();

    let mut statuses = Vec::new();
    for attempt in 0..3 {
        let page = format!("{attempt:032x}");
        let body = json!({
            "version": 1, "connection": "c", "page": page, "csrf": "x", "revision": 0,
            "event_id": format!("r{attempt}"), "kind": "remount", "target": "/p",
            "updates": [], "calls": [],
        });
        let request = Request::post("/_livecell")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        statuses.push(router.clone().oneshot(request).await.unwrap().status());
    }
    // 重挂 POST 不带 cookie 也会在本机铸造 page：第三个在读 body 之前被拒，不占 page 名额。
    assert_eq!(
        statuses,
        [
            StatusCode::OK,
            StatusCode::OK,
            StatusCode::TOO_MANY_REQUESTS
        ]
    );
    assert_eq!(runtime.metrics_snapshot().pages, 2);
    running.shutdown().await.unwrap();
}
