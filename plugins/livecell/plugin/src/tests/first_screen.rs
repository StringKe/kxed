//! forward 关闭时首屏 mount 的来源准入。

use crate::LivecellPlugin;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use kxed_core::testing::PluginHarness;
use kxed_livecell::{
    ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, RenderContext,
};
use serde_json::json;
use tower::ServiceExt;

struct Plain;

impl LiveComponent for Plain {
    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _: RenderContext<'_>) -> Html {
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
        .config_override("livecell.forward.source_rps", json!(1))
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
    // burst = 2 × source_rps：第三个不带 cookie 的首屏在 mount 之前被拒，不占 page 名额。
    assert_eq!(
        statuses,
        [
            StatusCode::OK,
            StatusCode::OK,
            StatusCode::TOO_MANY_REQUESTS
        ]
    );
    assert!(retry_after.is_some());
    assert_eq!(runtime.stats().pages, 2);
    running.shutdown().await.unwrap();
}
