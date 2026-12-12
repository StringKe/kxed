use crate::livecell::LivecellPlugin;
use axum::body::Body;
use axum::http::header::{
    CACHE_CONTROL, CONTENT_TYPE, COOKIE, ETAG, IF_NONE_MATCH, SET_COOKIE, VARY,
};
use axum::http::{Request, StatusCode};
use axum::Router;
use kxed_core::testing::PluginHarness;
use kxed_livecell::{
    ComponentEvent, EventCtx, LiveComponent, MountCtx, RenderCtx, RenderSink,
};
use serde_json::{json, Value};
use tower::ServiceExt;

struct Doc {
    name: String,
}

impl LiveComponent for Doc {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> kxed_livecell::LiveResult {
        self.name = ctx.param("name").unwrap_or("home").to_string();
        Ok(())
    }

    async fn event(
        &mut self,
        _event: ComponentEvent,
        _ctx: &mut EventCtx<'_>,
    ) -> kxed_livecell::LiveResult {
        Ok(())
    }

    fn render(&self, _: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_escaped(&format!("doc {}", self.name));
    }
}

/// 把读者的身份写进输出：这是缓存页绝不能有的内容。
struct Greeter(String);

impl LiveComponent for Greeter {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> kxed_livecell::LiveResult {
        self.0 = ctx.viewer().subject().unwrap_or("guest").to_string();
        Ok(())
    }

    async fn event(
        &mut self,
        _event: ComponentEvent,
        _ctx: &mut EventCtx<'_>,
    ) -> kxed_livecell::LiveResult {
        Ok(())
    }

    fn render(&self, _: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_escaped(&format!("hello {}", self.0));
    }
}

async fn site() -> (kxed_core::testing::RunningPluginHarness, Router) {
    let plugin = LivecellPlugin::new()
        .cacheable_page("/docs/{name}", || Doc {
            name: String::new(),
        })
        .unwrap()
        .cacheable_page("/whoami", || Greeter(String::new()))
        .unwrap()
        .page("/account", || Doc {
            name: "account".to_string(),
        })
        .unwrap();
    let running = PluginHarness::new()
        .plugin(plugin)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    (running, router)
}

async fn get(router: &Router, path: &str, headers: &[(&str, &str)]) -> axum::response::Response {
    let mut request = Request::get(path);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    router
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap()
}

async fn text(response: axum::response::Response) -> String {
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[tokio::test]
async fn a_cacheable_first_screen_is_public_cookie_free_and_revalidates_by_etag() {
    let (mut running, router) = site().await;
    let response = get(&router, "/docs/intro", &[]).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[CACHE_CONTROL], "public, max-age=300");
    assert_eq!(response.headers()[VARY], "accept-language");
    assert!(response.headers().get(SET_COOKIE).is_none());
    let etag = response.headers()[ETAG].to_str().unwrap().to_string();
    let html = text(response).await;
    assert!(html.contains("data-livecell-detached"), "{html}");
    assert!(html.contains("doc intro"), "{html}");

    // 带着别人的 cookie 与不带 cookie 拿到同一份字节：响应不随会话变化，缓存层才能共用它。
    let other = get(
        &router,
        "/docs/intro",
        &[(
            COOKIE.as_str(),
            "kxed_livecell_session=0123456789abcdef0123456789abcdef",
        )],
    )
    .await;
    assert!(other.headers().get(SET_COOKIE).is_none());
    assert_eq!(other.headers()[ETAG].to_str().unwrap(), etag);
    assert_eq!(text(other).await, html);

    let revalidated = get(&router, "/docs/intro", &[(IF_NONE_MATCH.as_str(), &etag)]).await;
    assert_eq!(revalidated.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(revalidated.headers()[ETAG].to_str().unwrap(), etag);
    assert!(revalidated.headers().get(SET_COOKIE).is_none());

    let changed = get(&router, "/docs/other", &[]).await;
    assert_ne!(changed.headers()[ETAG].to_str().unwrap(), etag);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn pages_that_are_not_declared_cacheable_keep_their_session_and_no_store() {
    let (mut running, router) = site().await;
    let response = get(&router, "/account", &[]).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
    assert!(response.headers().get(SET_COOKIE).is_some());
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_first_interaction_mounts_a_session_page_that_receives_events() {
    let (mut running, router) = site().await;
    let html = text(get(&router, "/docs/intro", &[]).await).await;
    assert!(html.contains("data-livecell-page=\"detached\""), "{html}");

    let post = |body: Value, cookie: Option<String>| {
        let router = router.clone();
        async move {
            let mut request = Request::post("/_livecell").header(CONTENT_TYPE, "application/json");
            if let Some(cookie) = cookie {
                request = request.header(COOKIE, cookie);
            }
            let response = router
                .oneshot(request.body(Body::from(body.to_string())).unwrap())
                .await
                .unwrap();
            let status = response.status();
            let cookie = response.headers().get(SET_COOKIE).map(|value| {
                value
                    .to_str()
                    .unwrap()
                    .split(';')
                    .next()
                    .unwrap()
                    .to_string()
            });
            let body: Value = serde_json::from_str(&text(response).await).unwrap();
            (status, cookie, body)
        }
    };
    let (status, cookie, attached) = post(
        json!({
            "version": 1, "connection": "detached", "page": "detached", "csrf": "detached",
            "revision": 0, "event_id": "attach-1", "kind": "remount", "target": "/docs/intro",
        }),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{attached}");
    let cookie = cookie.expect("the mount issues the session cookie");
    assert!(cookie.starts_with("kxed_livecell_session="));
    assert_ne!(attached["page"], "detached");
    assert_eq!(attached["effects"][0]["target"], "detached");

    let (status, _, event) = post(
        json!({
            "version": 1, "connection": attached["connection"], "page": attached["page"],
            "csrf": attached["csrf"], "revision": attached["revision"], "event_id": "event-1",
            "kind": "event", "target": "ping", "calls": [{"method": "ping", "params": []}],
        }),
        Some(cookie),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{event}");
    assert!(event["error"].is_null(), "{event}");
    running.shutdown().await.unwrap();
}

#[cfg(debug_assertions)]
#[tokio::test]
async fn a_cacheable_page_that_shows_the_viewer_fails_instead_of_being_cached() {
    let (mut running, router) = site().await;
    let response = get(&router, "/whoami", &[]).await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(response.headers().get(ETAG).is_none());
    assert!(response.headers().get(SET_COOKIE).is_none());
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_cacheable_first_screen_negotiates_locale_from_accept_language_ignoring_cookies() {
    use axum::http::header::ACCEPT_LANGUAGE;

    struct Localized;

    impl LiveComponent for Localized {
        async fn event(
            &mut self,
            _: ComponentEvent,
            _: &mut EventCtx<'_>,
        ) -> kxed_livecell::LiveResult {
            Ok(())
        }

        fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
            sink.buf.push_escaped(&format!("locale={}", ctx.locale()));
        }
    }

    let messages =
        kxed_livecell::sdui::i18n::Builtin::new(&[("en", "k = v"), ("zh-CN", "k = v")]).unwrap();
    let plugin = LivecellPlugin::new()
        .with_messages(&messages)
        .unwrap()
        .cacheable_page("/landing", || Localized)
        .unwrap();
    let mut running = PluginHarness::new()
        .config_override("i18n.supported", json!(["en", "zh-CN"]))
        .plugin(plugin)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();

    let baseline = get(&router, "/landing", &[]).await;
    let baseline_etag = baseline.headers()[ETAG].to_str().unwrap().to_owned();
    let baseline_html = text(baseline).await;
    assert!(baseline_html.contains("locale=en"), "{baseline_html}");

    let with_cookie = get(
        &router,
        "/landing",
        &[(COOKIE.as_str(), "kxed_locale=zh-CN")],
    )
    .await;
    assert_eq!(with_cookie.headers()[ETAG].to_str().unwrap(), baseline_etag);
    assert_eq!(text(with_cookie).await, baseline_html);

    let zh = get(&router, "/landing", &[(ACCEPT_LANGUAGE.as_str(), "zh-CN")]).await;
    assert_ne!(zh.headers()[ETAG].to_str().unwrap(), baseline_etag);
    let zh_html = text(zh).await;
    assert!(zh_html.contains("locale=zh-CN"), "{zh_html}");
    running.shutdown().await.unwrap();
}
