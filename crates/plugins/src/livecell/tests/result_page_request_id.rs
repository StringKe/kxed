//! 根错误页（站点里没有路由接住的地址、首屏拒权）显示请求上下文里的请求编号。

use crate::livecell::LivecellPlugin;
use kxed_core::RequestContext;
use kxed_core::http::Router;
use kxed_core::http::body::Body;
use kxed_core::http::{Request, StatusCode, header};
use kxed_core::testing::PluginHarness;
use kxed_livecell::{LiveComponent, LiveError, LiveResult, MountCtx, RenderCtx, RenderSsr};
use serde_json::json;

struct Denied;

impl LiveComponent for Denied {
    async fn mount(&mut self, _ctx: &mut MountCtx<'_>) -> LiveResult {
        Err(LiveError::forbidden("no access"))
    }

    fn render(&self, _: RenderCtx<'_>) -> impl RenderSsr {
        "unreachable"
    }
}

#[tokio::test]
async fn root_404_and_403_pages_show_the_request_id() {
    let livecell = LivecellPlugin::new();
    livecell.runtime().page("/denied", || Denied).unwrap();
    let mut running = PluginHarness::new()
        .config_override("livecell.forward.enabled", json!("false"))
        .plugin(livecell)
        .boot_http(
            Router::new().fallback(crate::livecell::not_found_page),
            None,
        )
        .await
        .unwrap();
    let router = running.http().unwrap();
    let marker = r#"class="kxed-result-request-id""#;
    for (path, expected) in [
        ("/nope", StatusCode::NOT_FOUND),
        ("/denied", StatusCode::FORBIDDEN),
    ] {
        for (id, encoded) in [
            ("req-nope", "req-nope"),
            ("req-denied", "req-denied"),
            ("请求-123", "请求-123"),
            ("a&b", "a&amp;b"),
        ] {
            let request = Request::get(path)
                .extension(RequestContext::new(id, running.app_state()))
                .header(header::ACCEPT, "text/html")
                .body(Body::empty())
                .unwrap();
            let response = router.clone().call_oneshot(request).await;
            assert_eq!(response.status(), expected, "{path}");
            let bytes = kxed_core::http::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let html = std::str::from_utf8(&bytes).unwrap();
            assert_eq!(html.matches(marker).count(), 1, "{path} {id}");
            let code = format!("<code><!--kx:t-->{encoded}<!--/kx:t--></code>");
            assert_eq!(html.matches(&code).count(), 1, "{path} {id}");
            let copy = format!(r#"data-livecell-copy="{encoded}""#);
            assert_eq!(html.matches(&copy).count(), 1, "{path} {id}");
        }
    }

    let response = crate::livecell::not_found_page(
        running.app().clone(),
        kxed_core::http::extract::OriginalUri("/nope".parse().unwrap()),
        kxed_core::http::HeaderMap::from_iter([(header::ACCEPT, "text/html".parse().unwrap())]),
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let bytes = kxed_core::http::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let html = std::str::from_utf8(&bytes).unwrap();
    assert!(html.contains("</html>"));
    assert!(!html.contains(marker));
    assert!(!html.contains("data-livecell-copy="));
    running.shutdown().await.unwrap();
}
