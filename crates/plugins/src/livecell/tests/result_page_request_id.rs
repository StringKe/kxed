//! 根错误页（站点里没有路由接住的地址、首屏拒权）显示请求上下文里的请求编号。

use crate::livecell::LivecellPlugin;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::middleware::{from_fn, Next};
use axum::Router;
use kxed_core::testing::PluginHarness;
use kxed_core::RequestContext;
use kxed_livecell::{LiveComponent, LiveError, LiveResult, MountCtx, RenderCtx, RenderSsr};
use serde_json::json;
use tower::ServiceExt;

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
    let app_state = running.app_state();
    // 真实请求管线给每个请求建这份上下文，并用同一个编号写响应头 `x-request-id`。
    let router =
        running
            .http()
            .unwrap()
            .layer(from_fn(move |mut request: Request<Body>, next: Next| {
                let app_state = app_state.clone();
                async move {
                    let id = format!("req{}", request.uri().path().replace('/', "-"));
                    request
                        .extensions_mut()
                        .insert(RequestContext::new(id, app_state));
                    next.run(request).await
                }
            }));
    for (path, expected, id) in [
        ("/nope", StatusCode::NOT_FOUND, "req-nope"),
        ("/denied", StatusCode::FORBIDDEN, "req-denied"),
    ] {
        let request = Request::get(path)
            .header(header::ACCEPT, "text/html")
            .body(Body::empty())
            .unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), expected, "{path}");
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body = String::from_utf8_lossy(&body);
        assert!(body.contains("kxed-result-request-id"), "{path}: {body}");
        assert!(body.contains(id), "{path}: {id} not in {body}");
    }
    running.shutdown().await.unwrap();
}
