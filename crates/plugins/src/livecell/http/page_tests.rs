//! 首屏 `GET /admin` 同会话连续刷新淘汰与真正超限返回 `429 + Retry-After` 回归测试。

use crate::livecell::LivecellPlugin;
use kxed_core::http::Router;
use kxed_core::http::body::Body;
use kxed_core::http::header::{ACCEPT, ACCEPT_LANGUAGE, COOKIE, RETRY_AFTER, SET_COOKIE};
use kxed_core::http::{Request, StatusCode};
use kxed_core::testing::PluginHarness;
use kxed_livecell::{
    ClientKind, ClientMessage, ComponentEvent, EventCtx, LiveComponent, LiveResult, LivecellLimits,
    PROTOCOL_VERSION, RenderCtx, RenderSsr, Viewer,
};
use serde_json::json;

struct AdminPage;

impl LiveComponent for AdminPage {
    async fn event(&mut self, _: ComponentEvent, _: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, _: RenderCtx<'_>) -> impl RenderSsr {
        "admin-dashboard-ok"
    }
}

fn cookie_pair(response: &kxed_core::http::response::Response) -> Option<String> {
    response
        .headers()
        .get(SET_COOKIE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .map(str::to_owned)
}

fn session_value(cookie: &str) -> &str {
    cookie
        .split_once('=')
        .map(|(_, value)| value)
        .expect("session cookie pair")
}

#[tokio::test]
async fn rapid_same_session_admin_refreshes_evict_idle_pages_and_all_return_200() {
    let livecell = LivecellPlugin::with_limits(LivecellLimits {
        max_pages_per_session: 2,
        ..LivecellLimits::default()
    })
    .unwrap()
    .page("/admin", || AdminPage)
    .unwrap();
    let runtime = livecell.runtime();
    let mut running = PluginHarness::new()
        .config_override("livecell.forward.enabled", json!("false"))
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();

    let first = router
        .clone()
        .call_oneshot(
            Request::get("/admin")
                .header(ACCEPT, "text/html")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(first.status(), StatusCode::OK);
    let session_cookie = cookie_pair(&first).expect("initial session cookie");

    // 同一会话连续快速发起 10 次整页 GET /admin（远超 max_pages_per_session = 2），全部返回 200 且保留原 session。
    for idx in 0..10 {
        let response = router
            .clone()
            .call_oneshot(
                Request::get("/admin")
                    .header(ACCEPT, "text/html")
                    .header(COOKIE, &session_cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(
            response.status(),
            StatusCode::OK,
            "refresh #{idx} should succeed instead of returning 413/429"
        );
        assert_eq!(
            cookie_pair(&response).as_deref(),
            Some(session_cookie.as_str()),
            "refresh #{idx} should keep the same session"
        );
        let body = kxed_core::http::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert!(String::from_utf8_lossy(&body).contains("admin-dashboard-ok"));
    }
    assert!(runtime.metrics_snapshot().pages <= 2);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn active_session_page_limit_returns_429_with_retry_after_never_413() {
    let livecell = LivecellPlugin::with_limits(LivecellLimits {
        max_pages_per_session: 2,
        ..LivecellLimits::default()
    })
    .unwrap()
    .page("/admin", || AdminPage)
    .unwrap();
    let runtime = livecell.runtime();
    let mut running = PluginHarness::new()
        .config_override("livecell.forward.enabled", json!("false"))
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();

    // 在同一会话里建立 2 个活跃连接，占满 max_pages_per_session = 2。
    let viewer = Viewer::anonymous();
    let p1 = runtime.mount("/admin", None, viewer.clone()).await.unwrap();
    let p2 = runtime
        .mount_in_session("/admin", None, viewer.clone(), Some(&p1.session))
        .await
        .unwrap();
    for (idx, mounted) in [&p1, &p2].into_iter().enumerate() {
        runtime
            .connect(
                ClientMessage {
                    version: PROTOCOL_VERSION,
                    kind: ClientKind::Connect,
                    page: mounted.page.clone(),
                    connection: mounted.connection.clone(),
                    csrf: mounted.csrf.clone(),
                    event_id: format!("connect-{idx}"),
                    revision: 0,
                    guard: mounted.guard.clone(),
                    target: "connect".to_string(),
                    payload: json!({}),
                    updates: Vec::new(),
                    calls: Vec::new(),
                    last_applied_seq: None,
                },
                &viewer,
            )
            .await
            .unwrap();
    }
    let session_cookie = format!("kxed_livecell_session={}", p1.session);
    assert_eq!(session_value(&session_cookie), p1.session);

    // 浏览器 HTML 请求真正超限时返回 429 + Retry-After，文案清晰提示稍后重试，绝非 413「页面无法打开」。
    let html_resp = router
        .clone()
        .call_oneshot(
            Request::get("/admin")
                .header(ACCEPT, "text/html")
                .header(ACCEPT_LANGUAGE, "zh-CN")
                .header(COOKIE, &session_cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(html_resp.status(), StatusCode::TOO_MANY_REQUESTS);
    let retry_after = html_resp
        .headers()
        .get(RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    assert!(
        retry_after.is_some_and(|secs| secs > 0),
        "429 must include a positive numeric Retry-After header"
    );
    let html = String::from_utf8(
        kxed_core::http::body::to_bytes(html_resp.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains("429"), "{html}");
    assert!(
        html.contains("请求过于频繁") || html.contains("Too many requests"),
        "{html}"
    );
    assert!(
        !html.contains("页面无法打开") && !html.contains("The page could not be opened"),
        "{html}"
    );

    // 非 HTML 请求同样返回 429 + Retry-After。
    let json_resp = router
        .clone()
        .call_oneshot(
            Request::get("/admin")
                .header(COOKIE, &session_cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(json_resp.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(json_resp.headers().contains_key(RETRY_AFTER));

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn livecell_http_error_paths_return_structured_app_err_json() {
    let livecell = LivecellPlugin::new().page("/admin", || AdminPage).unwrap();
    let mut running = PluginHarness::new()
        .config_override("livecell.forward.enabled", json!("false"))
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();

    // 不支持的 HTTP 方法走 AppErr JSON 405，不返回裸 StatusCode。
    let method_resp = router
        .clone()
        .call_oneshot(Request::put("/_livecell").body(Body::empty()).unwrap())
        .await;
    assert_eq!(method_resp.status(), StatusCode::METHOD_NOT_ALLOWED);
    let method_body = kxed_core::http::body::to_bytes(method_resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let method_json: serde_json::Value =
        serde_json::from_slice(&method_body).expect("405 AppErr JSON");
    assert_eq!(method_json["error"], "livecell_method_unsupported");

    // 缺少 Content-Length 的上传请求走 AppErr JSON 411，不返回裸 StatusCode。
    let upload_resp = router
        .clone()
        .call_oneshot(
            Request::post("/_livecell/upload")
                .header("x-kxed-page", "p1")
                .header("x-kxed-connection", "c1")
                .header("x-kxed-csrf", "t1")
                .header("x-kxed-revision", "1")
                .header("x-kxed-upload-field", "file")
                .header("x-kxed-upload-name", "a.txt")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(upload_resp.status(), StatusCode::LENGTH_REQUIRED);
    let upload_body = kxed_core::http::body::to_bytes(upload_resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let upload_json: serde_json::Value =
        serde_json::from_slice(&upload_body).expect("411 AppErr JSON");
    assert_eq!(upload_json["error"], "livecell_length_required");

    // 无 LivecellRuntime 时 not_found_page 返回结构化 404 AppErr JSON。
    let nf_resp = crate::livecell::not_found_page(
        kxed_core::AppCtx::new(kxed_core::plugin::AppState::default()),
        kxed_core::http::extract::OriginalUri("/missing".parse().unwrap()),
        kxed_core::http::HeaderMap::new(),
    )
    .await;
    assert_eq!(nf_resp.status(), StatusCode::NOT_FOUND);
    let nf_body = kxed_core::http::body::to_bytes(nf_resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let nf_json: serde_json::Value = serde_json::from_slice(&nf_body).expect("404 AppErr JSON");
    assert!(nf_json["message"].as_str().is_some_and(|m| !m.is_empty()));

    running.shutdown().await.unwrap();
}
