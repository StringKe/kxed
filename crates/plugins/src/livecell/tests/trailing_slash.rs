//! 页面地址带尾斜杠时永久重定向到无斜杠的规范地址，查询串原样保留。

use crate::livecell::LivecellPlugin;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use kxed_core::testing::PluginHarness;
use kxed_livecell::{
    ComponentEvent, EventCtx, LiveComponent, LiveResult, RenderCtx, RenderSink,
};
use tower::ServiceExt;

struct Plain;

impl LiveComponent for Plain {
    async fn event(&mut self, _event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, _: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("plain");
    }
}

#[tokio::test]
async fn trailing_slash_pages_redirect_to_the_canonical_address() {
    let livecell = LivecellPlugin::new();
    let runtime = livecell.runtime();
    runtime.page("/", || Plain).unwrap();
    runtime.page("/items", || Plain).unwrap();
    runtime.page("/items/{id}", || Plain).unwrap();
    let mut running = PluginHarness::new()
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    let get = |uri: &'static str| {
        let router = router.clone();
        async move {
            let response = router
                .oneshot(Request::get(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            let location = response
                .headers()
                .get(header::LOCATION)
                .map(|value| value.to_str().unwrap().to_owned());
            (response.status(), location)
        }
    };

    for (uri, target) in [
        ("/items/", "/items"),
        ("/items/7/", "/items/7"),
        ("/items/7/?tab=2", "/items/7?tab=2"),
    ] {
        let (status, location) = get(uri).await;
        assert_eq!(status, StatusCode::PERMANENT_REDIRECT, "{uri}");
        assert_eq!(location.as_deref(), Some(target), "{uri}");
    }
    for uri in ["/", "/items", "/items/7"] {
        assert_eq!(get(uri).await.0, StatusCode::OK, "{uri}");
    }
    running.shutdown().await.unwrap();
}
