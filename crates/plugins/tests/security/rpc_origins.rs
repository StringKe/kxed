//! `SecurityPlugin` 把 `security.cors.allow_origins` 发布给 `/_rpc`：列出的外部 origin 带 cookie 身份能写，没列出的被拒。

use http_body_util::BodyExt;
use kxed_core::http::Request;
use kxed_core::http::Router;
use kxed_core::http::StatusCode;
use kxed_core::http::middleware::Next;
use kxed_core::http::{Body, Bytes};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, AppErr, GuardName, Identity, RequestContext};
use kxed_plugins::security::SecurityPlugin;
use kxed_runtime::procedure::{ProcedurePlugin, mutation};
use std::sync::Arc;

#[mutation(name = "origins.touch")]
async fn touch(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("touched".to_owned())
}

/// cookie 会话身份：scheme 是 `session`，`/_rpc` 对它做跨源判定。
fn as_session(http: Router, app: kxed_core::plugin::AppState) -> Router {
    let identity =
        Arc::new(Identity::new(GuardName::new("user").unwrap(), "ann", "session").unwrap());
    http.layer(kxed_core::http::middleware::from_fn(
        move |mut request: Request, next: Next| {
            let (identity, app) = (identity.clone(), app.clone());
            async move {
                if request.extensions().get::<RequestContext>().is_none() {
                    let context = RequestContext::new("rpc-origins", app);
                    context.set_identity(identity).unwrap();
                    request.extensions_mut().insert(context);
                }
                next.run(request).await
            }
        },
    ))
}

async fn from(http: &Router, origin: &str) -> (StatusCode, String) {
    let request = kxed_core::http::Request::post("/_rpc/origins.touch")
        .header("content-type", "application/json")
        .header("cookie", "sid=1")
        .header("sec-fetch-site", "cross-site")
        .header("origin", origin)
        .body(Body::from("null"))
        .unwrap();
    let response = http.call_oneshot(request).await;
    let status = response.status();
    let body: Bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&body).into_owned())
}

#[tokio::test]
async fn a_cookie_write_from_a_listed_origin_passes_and_an_unlisted_one_is_refused() {
    let mut running = PluginHarness::new()
        .config_override(
            "security.cors.allow_origins",
            serde_json::json!(["https://spa.example.com"]),
        )
        .plugin(SecurityPlugin::new())
        .plugin(ProcedurePlugin::new())
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let http = as_session(running.http().unwrap(), running.app_state());

    let (status, body) = from(&http, "https://spa.example.com").await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, body) = from(&http, "https://evil.example.com").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    running.shutdown().await.unwrap();
}
