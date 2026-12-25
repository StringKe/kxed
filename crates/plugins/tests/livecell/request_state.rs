//! handler 参数 `RequestViewer` 与 `RequestLanguage` 在没有安装 `LivecellPlugin`（也没有 `I18nPlugin`）的应用里的结论。

use kxed_core::http::Router;
use kxed_core::http::body::{Body, to_bytes};
use kxed_core::http::router::get;
use kxed_core::http::{Request, StatusCode};
use kxed_core::testing::PluginHarness;
use kxed_plugins::livecell::{RequestLanguage, RequestViewer};
use serde_json::Value;

async fn get_body(router: &Router, path: &str) -> (StatusCode, String) {
    let request = Request::get(path).body(Body::empty()).unwrap();
    let response = router.clone().call_oneshot(request).await;
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, String::from_utf8(body.to_vec()).unwrap())
}

#[tokio::test]
async fn a_request_language_without_any_language_plugin_is_500_state_not_registered() {
    async fn language(language: RequestLanguage) -> String {
        language.locale().to_string()
    }
    let mut running = PluginHarness::new()
        .boot_http(Router::new().route("/api/language", get(language)), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    let (status, body) = get_body(&router, "/api/language").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    let error: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(error["error"], "state_not_registered", "{body}");
    running.shutdown().await.unwrap();
}

/// `RequestViewer` 只读请求身份和 `auth.guard_paths`，不依赖 `LivecellPlugin` 的状态：没有身份时是匿名 viewer。
#[tokio::test]
async fn a_request_viewer_without_livecell_is_the_anonymous_viewer() {
    async fn viewer(viewer: RequestViewer) -> String {
        format!("{} {:?}", viewer.is_authenticated(), viewer.guard())
    }
    let mut running = PluginHarness::new()
        .boot_http(Router::new().route("/api/viewer", get(viewer)), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    let (status, body) = get_body(&router, "/api/viewer").await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, "false None"));
    running.shutdown().await.unwrap();
}
