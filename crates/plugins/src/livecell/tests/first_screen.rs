//! forward 关闭时首屏 mount 与重挂的来源准入，以及首屏失败按请求方给结果页或 JSON。

use crate::livecell::LivecellPlugin;
use kxed_core::http::Router;
use kxed_core::http::body::Body;
use kxed_core::http::{Request, StatusCode, header};
use kxed_core::testing::PluginHarness;
use kxed_livecell::{
    Catalog, ComponentEvent, EventCtx, LiveComponent, LiveError, LiveResult, MountCtx, RenderCtx,
    RenderSsr,
};
use serde_json::json;

struct Plain;

impl LiveComponent for Plain {
    async fn event(&mut self, _event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, _: RenderCtx<'_>) -> impl RenderSsr {
        "plain"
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
            .call_oneshot(Request::get("/p").body(Body::empty()).unwrap())
            .await;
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

struct Gone;

impl LiveComponent for Gone {
    fn status(&self) -> Option<u16> {
        Some(404)
    }

    async fn event(&mut self, _event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, _: RenderCtx<'_>) -> impl RenderSsr {
        "gone page body"
    }
}

#[tokio::test]
async fn a_component_declaring_404_answers_the_first_screen_with_404_and_its_own_body_and_session()
{
    let livecell = LivecellPlugin::new();
    livecell.runtime().page("/gone", || Gone).unwrap();
    livecell.runtime().page("/plain", || Plain).unwrap();
    let mut running = PluginHarness::new()
        .config_override("livecell.forward.enabled", json!("false"))
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    let get = |path: &'static str| {
        let router = router.clone();
        async move {
            router
                .call_oneshot(
                    Request::get(path)
                        .header(header::ACCEPT, "text/html")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
        }
    };
    let gone = get("/gone").await;
    assert_eq!(gone.status(), StatusCode::NOT_FOUND);
    assert!(gone.headers().contains_key(header::SET_COOKIE));
    let body = kxed_core::http::body::to_bytes(gone.into_body(), usize::MAX)
        .await
        .unwrap();
    assert!(String::from_utf8_lossy(&body).contains("gone page body"));
    assert_eq!(get("/plain").await.status(), StatusCode::OK);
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

    fn render(&self, _: RenderCtx<'_>) -> impl RenderSsr {
        "unreachable"
    }
}

async fn open_denied(accept: Option<&str>) -> (StatusCode, String, String) {
    let headers: Vec<_> = accept
        .map(|accept| (header::ACCEPT, accept))
        .into_iter()
        .collect();
    open_denied_with(LivecellPlugin::new(), &["en"], &headers).await
}

async fn open_denied_with(
    livecell: LivecellPlugin,
    supported: &[&str],
    headers: &[(header::HeaderName, &str)],
) -> (StatusCode, String, String) {
    Box::pin(open_denied_with_inner(livecell, supported, headers)).await
}

async fn open_denied_with_inner(
    livecell: LivecellPlugin,
    supported: &[&str],
    headers: &[(header::HeaderName, &str)],
) -> (StatusCode, String, String) {
    livecell.runtime().page("/denied", || Denied).unwrap();
    let mut running = PluginHarness::new()
        .config_override("livecell.forward.enabled", json!("false"))
        .config_override("i18n.supported", json!(supported))
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let mut request = Request::get("/denied");
    for (name, value) in headers {
        request = request.header(name, *value);
    }
    let response = running
        .http()
        .unwrap()
        .call_oneshot(request.body(Body::empty()).unwrap())
        .await;
    let status = response.status();
    let content_type = response.headers()[header::CONTENT_TYPE]
        .to_str()
        .unwrap()
        .to_string();
    let body = kxed_core::http::body::to_bytes(response.into_body(), usize::MAX)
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
    assert!(
        body.contains("><!--kx:t-->Access denied<!--/kx:t--></h1>"),
        "{body}"
    );
    assert!(body.contains("no access to this panel"), "{body}");
    assert!(body.contains(r#"href="/""#), "{body}");
    // 结果页读同一份 token 与按钮样式；没有 Fly 账户路由时不给换租户的出口。
    assert!(body.contains("--kxed-"), "{body}");
    assert!(body.contains("kxed-button"), "{body}");
    assert!(!body.contains(r#"href="/account"#), "{body}");
}

/// 结果页的 `livecell-failure-*` 与其他内置文案同一种查找顺序：应用目录里这种语言的条目优先，第三种语言只由应用目录提供，应用没写的 zh-CN 仍取内置中文。
#[tokio::test]
async fn the_result_page_reads_the_application_catalog_first() {
    let catalog = || {
        Catalog::builder()
            .add_ftl("en", "livecell-failure-forbidden = No entry")
            .unwrap()
            .add_ftl("zh-CN", "app-title = 订单")
            .unwrap()
            .add_ftl(
                "ja",
                "livecell-failure-forbidden = アクセスできません\nlivecell-failure-home = ホームへ戻る",
            )
            .unwrap()
            .build()
    };
    for (language, title, home) in [
        (
            "en",
            "><!--kx:t-->No entry<!--/kx:t--></h1>",
            "Back to home",
        ),
        (
            "ja",
            "><!--kx:t-->アクセスできません<!--/kx:t--></h1>",
            "ホームへ戻る",
        ),
        ("zh-CN", "><!--kx:t-->无权访问<!--/kx:t--></h1>", "返回首页"),
    ] {
        let livecell = LivecellPlugin::new().with_catalog(catalog());
        let headers = [
            (header::ACCEPT, "text/html"),
            (header::ACCEPT_LANGUAGE, language),
        ];
        let (status, _, body) = open_denied_with(livecell, &["en", "zh-CN", "ja"], &headers).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(body.contains(title), "{language}: {body}");
        assert!(body.contains(home), "{language}: {body}");
        assert!(
            body.contains(&format!("lang=\"{language}\"")),
            "{language}: {body}"
        );
    }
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
    assert_eq!(body["error"], "component_forbidden");
    assert_eq!(body["message"], "no access to this panel");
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
        statuses.push(router.clone().call_oneshot(request).await.status());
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
#[tokio::test]
async fn remount_preserves_the_form_context_of_the_first_screen() {
    let harness = PluginHarness::new()
        .config_override("livecell.forward.enabled", json!("false"))
        .config_override("livecell.recovery", json!("true"));
    let mut fixture = super::support::Fixture::boot(harness).await;
    for signed_in in [false, true] {
        if signed_in {
            fixture.browser.login("user", "7").await;
        }
        for path in ["/desk", "/desk/other"] {
            let page = fixture.browser.open(path).await;
            let initial = fixture
                .form_context
                .lock()
                .unwrap()
                .take()
                .expect("initial mount");
            assert_eq!(initial, (signed_in, signed_in), "{path}");
            let (status, _) = fixture
                .browser
                .command(&page, Some(&page.guard), "remount", path, None)
                .await;
            assert_eq!(status, StatusCode::OK);
            let restored = fixture
                .form_context
                .lock()
                .unwrap()
                .take()
                .expect("remount");
            assert_eq!(restored, initial, "{path}");
        }
    }
    fixture.running.shutdown().await.unwrap();
}
