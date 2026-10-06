//! Livecell 路由自带 CSP：SecurityPlugin 的全站默认 `default-src 'none'` 不覆盖它，
//! 过宽或封死的 `livecell.content_security_policy` 让启动失败。

use crate::LivecellPlugin;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::routing::get;
use axum::Router;
use kxed_core::testing::PluginHarness;
use kxed_livecell::{
    ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, RenderContext, REQUIRED_CSP,
};
use kxed_plugin_security::SecurityPlugin;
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

fn livecell() -> LivecellPlugin {
    let livecell = LivecellPlugin::new();
    livecell.runtime().page("/p", || Plain).unwrap();
    livecell
}

async fn csp_of(router: &Router, path: &str) -> Option<String> {
    let response = router
        .clone()
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK, "{path}");
    response
        .headers()
        .get(header::CONTENT_SECURITY_POLICY)
        .map(|value| value.to_str().unwrap().to_string())
}

#[tokio::test]
async fn livecell_routes_keep_their_own_policy_under_the_global_default() {
    let app = Router::new().route("/plain", get(|| async { "ok" }));
    let mut running = PluginHarness::new()
        .config_override("security.body_limit_bytes", json!(4 * 1024 * 1024))
        .plugin(SecurityPlugin::new())
        .plugin(livecell())
        .boot_http(app, None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    assert_eq!(csp_of(&router, "/p").await.as_deref(), Some(REQUIRED_CSP));
    let global = csp_of(&router, "/plain").await.unwrap();
    assert!(global.contains("default-src 'none'"), "{global}");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_configured_policy_is_served_on_livecell_routes() {
    let policy = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; connect-src 'self'; base-uri 'none'; frame-ancestors 'self'";
    let mut running = PluginHarness::new()
        .config_override("livecell.content_security_policy", json!(policy))
        .plugin(livecell())
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    assert_eq!(csp_of(&router, "/p").await.as_deref(), Some(policy));
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_permissive_or_blocking_policy_fails_the_boot() {
    for policy in [
        "default-src 'self'; script-src 'self' 'unsafe-eval'; style-src 'unsafe-inline'; base-uri 'none'; frame-ancestors 'none'",
        "default-src 'self' 'unsafe-inline'; base-uri 'none'",
        "default-src 'none'; base-uri 'none'; frame-ancestors 'none'",
        "",
    ] {
        let booted = PluginHarness::new()
            .config_override("livecell.content_security_policy", json!(policy))
            .plugin(livecell())
            .boot_http(Router::new(), None)
            .await;
        assert!(booted.is_err(), "{policy}");
    }
}
