use crate::cache::CachePlugin;
use crate::livecell::LivecellPlugin;
use axum::body::Body;
use axum::http::header::{
    AUTHORIZATION, CACHE_CONTROL, COOKIE, ETAG, HOST, IF_NONE_MATCH, SET_COOKIE, VARY,
};
use axum::http::{Request, StatusCode};
use axum::middleware::{from_fn, Next};
use axum::Router;
use kxed_core::testing::PluginHarness;
use kxed_core::{GuardName, Identity, RequestContext};
use kxed_livecell::{ComponentEvent, EventCtx, LiveComponent, MountCtx, RenderCtx, RenderSink};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tower::ServiceExt;

struct CounterPage {
    mounts: Arc<AtomicUsize>,
}

impl LiveComponent for CounterPage {
    async fn mount(&mut self, _ctx: &mut MountCtx<'_>) -> kxed_livecell::LiveResult {
        self.mounts.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    async fn event(
        &mut self,
        _: ComponentEvent,
        _: &mut EventCtx<'_>,
    ) -> kxed_livecell::LiveResult {
        Ok(())
    }

    fn render(&self, _: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_escaped("cached landing");
    }
}

async fn send(
    router: &Router,
    uri: &str,
    headers: &[(&str, &str)],
) -> (StatusCode, axum::http::HeaderMap, String) {
    let mut req = Request::get(uri);
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let resp = router
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let map = resp.headers().clone();
    let body = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .unwrap();
    (status, map, String::from_utf8(body.to_vec()).unwrap())
}

#[tokio::test]
async fn cacheable_page_hits_server_html_cache_for_anonymous_requests_and_supports_304() {
    let mounts = Arc::new(AtomicUsize::new(0));
    let page_mounts = Arc::clone(&mounts);
    let plugin = LivecellPlugin::new()
        .cacheable_page("/landing", move || CounterPage {
            mounts: Arc::clone(&page_mounts),
        })
        .expect("register page");
    let mut running = PluginHarness::new()
        .plugin(CachePlugin::new())
        .plugin(plugin)
        .boot_http(Router::new(), None)
        .await
        .expect("boot");
    let router = running.http().expect("router");

    let (status, h1, body1) = send(&router, "/landing", &[(HOST.as_str(), "site.test")]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(h1[CACHE_CONTROL], "public, max-age=300");
    assert_eq!(h1[VARY], "Accept-Language, Cookie");
    assert!(h1.get(SET_COOKIE).is_none());
    assert!(body1.contains("cached landing"), "{body1}");
    let per_miss = mounts.load(Ordering::SeqCst);
    assert!(per_miss >= 1);
    let etag = h1[ETAG].to_str().expect("etag").to_owned();

    let (status, h2, body2) = send(&router, "/landing", &[(HOST.as_str(), "site.test")]).await;
    assert_eq!(
        (status, h2[ETAG].to_str().unwrap(), body2.as_str()),
        (StatusCode::OK, etag.as_str(), body1.as_str())
    );
    assert_eq!(mounts.load(Ordering::SeqCst), per_miss);

    let (status, h3, body3) = send(
        &router,
        "/landing",
        &[
            (HOST.as_str(), "site.test"),
            (IF_NONE_MATCH.as_str(), &etag),
        ],
    )
    .await;
    assert_eq!(
        (status, body3.is_empty(), h3[ETAG].to_str().unwrap()),
        (StatusCode::NOT_MODIFIED, true, etag.as_str())
    );
    assert_eq!(mounts.load(Ordering::SeqCst), per_miss);

    // 仅带语言 Cookie 允许命中服务端缓存，而切换 Host 产生独立缓存键。
    let (status, _, body4) = send(
        &router,
        "/landing",
        &[
            (HOST.as_str(), "site.test"),
            (COOKIE.as_str(), "kxed_locale=en"),
        ],
    )
    .await;
    assert_eq!((status, body4.as_str()), (StatusCode::OK, body1.as_str()));
    assert_eq!(mounts.load(Ordering::SeqCst), per_miss);

    let (status, _, body5) = send(&router, "/landing", &[(HOST.as_str(), "other.test")]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body5.contains("cached landing"), "{body5}");
    assert_eq!(mounts.load(Ordering::SeqCst), per_miss * 2);
    running.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn authenticated_or_stateful_requests_bypass_livecell_server_page_cache() {
    let mounts = Arc::new(AtomicUsize::new(0));
    let page_mounts = Arc::clone(&mounts);
    let plugin = LivecellPlugin::new()
        .cacheable_page("/landing", move || CounterPage {
            mounts: Arc::clone(&page_mounts),
        })
        .expect("register page");
    let mut running = PluginHarness::new()
        .plugin(CachePlugin::new())
        .plugin(plugin)
        .boot_http(Router::new(), None)
        .await
        .expect("boot");
    let app_state = running.app_state();
    let router = running.http().expect("router").layer(from_fn(
        move |mut request: Request<Body>, next: Next| {
            let app_state = app_state.clone();
            async move {
                if request.headers().contains_key("x-test-auth") {
                    let guard = GuardName::new("web").expect("guard");
                    let identity = Identity::new(guard, "user-42", "session").expect("identity");
                    let ctx = RequestContext::new("req-auth", app_state);
                    ctx.set_identity(Arc::new(identity)).expect("set identity");
                    request.extensions_mut().insert(ctx);
                }
                next.run(request).await
            }
        },
    ));

    let (status, _, _) = send(&router, "/landing", &[(HOST.as_str(), "site.test")]).await;
    assert_eq!(status, StatusCode::OK);
    let per_miss = mounts.load(Ordering::SeqCst);
    assert!(per_miss >= 1);

    let (status, _, _) = send(
        &router,
        "/landing",
        &[
            (HOST.as_str(), "site.test"),
            (AUTHORIZATION.as_str(), "Bearer token"),
        ],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(mounts.load(Ordering::SeqCst), per_miss * 2);

    let (status, _, _) = send(
        &router,
        "/landing",
        &[
            (HOST.as_str(), "site.test"),
            (COOKIE.as_str(), "session=abc"),
        ],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(mounts.load(Ordering::SeqCst), per_miss * 3);

    let (status, _, _) = send(
        &router,
        "/landing",
        &[(HOST.as_str(), "site.test"), ("x-test-auth", "1")],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(mounts.load(Ordering::SeqCst), per_miss * 4);
    running.shutdown().await.expect("shutdown");
}
