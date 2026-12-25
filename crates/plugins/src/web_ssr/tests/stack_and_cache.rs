use super::*;
use crate::web_ssr::config::{DEFAULT_DEBUG_STACK_LIMIT_BYTES, LimitOverrides};
use crate::web_ssr::runtime::{QuickJsSsrPool, SsrRuntime};
use crate::web_ssr::{
    DEFAULT_MEMORY_LIMIT_BYTES, DEFAULT_STACK_LIMIT_BYTES, WebSsrConfig, WebSsrPlugin,
    apply_cache_and_vary_headers_with_default,
};
use axum::body::Body;
use axum::http::header::{CACHE_CONTROL, SET_COOKIE, VARY};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigSection, GuardName, Identity, RequestContext};
use std::sync::Arc;

#[test]
fn resolve_limits_elevates_debug_stack_while_keeping_config_defaults_unchanged() {
    let defaults = WebSsrConfig::defaults();
    assert_eq!(
        defaults["max_stack_bytes"].as_u64(),
        Some(DEFAULT_STACK_LIMIT_BYTES as u64)
    );

    let cfg = WebSsrConfig::default();
    let resolved = cfg.resolve_limits(&LimitOverrides::default());
    if cfg!(debug_assertions) {
        assert_eq!(resolved.max_stack_bytes, DEFAULT_DEBUG_STACK_LIMIT_BYTES);
        assert!(resolved.use_large_stack_thread);
    } else {
        assert_eq!(resolved.max_stack_bytes, DEFAULT_STACK_LIMIT_BYTES);
        assert!(!resolved.use_large_stack_thread);
    }

    let large_override = cfg.resolve_limits(&LimitOverrides {
        max_stack_bytes: Some(2 * 1024 * 1024),
        ..LimitOverrides::default()
    });
    assert_eq!(large_override.max_stack_bytes, 2 * 1024 * 1024);
    assert!(large_override.use_large_stack_thread);

    let small_override = cfg.resolve_limits(&LimitOverrides {
        max_stack_bytes: Some(256 * 1024),
        ..LimitOverrides::default()
    });
    assert_eq!(small_override.max_stack_bytes, 256 * 1024);
    assert_eq!(
        small_override.use_large_stack_thread,
        cfg!(debug_assertions)
    );
}

#[tokio::test]
async fn deep_recursive_js_renders_on_large_stack_thread_without_overflow() {
    let ssr_js = r#"
        function dive(n, acc) {
            if (n <= 0) return acc;
            const local = { step: n, tag: 'frame-' + n };
            return dive(n - 1, acc + (local.step > 0 ? 1 : 0));
        }
        export async function render(req) {
            const m = /depth=(\d+)/.exec(req.url);
            const depth = m ? Number(m[1]) : 10;
            const total = dive(depth, 0);
            return { status: 200, html: `<p data-depth="${total}">ok</p>` };
        }
    "#;
    for depth in [5, 50, 90, 115, 130, 140] {
        let smoke = crate::web_ssr::smoke_check_ssr_bundle(
            ssr_js,
            crate::web_ssr::SmokeOptions {
                url: Some(format!("http://127.0.0.1/?depth={depth}")),
                ..crate::web_ssr::SmokeOptions::default()
            },
        )
        .await;
        assert!(smoke.is_ok(), "smoke depth={depth} failed: {smoke:?}");
    }

    let dir = make_ssr_dir(ssr_js);
    let (mut running, router) = boot_web_ssr(
        WebSsrPlugin::new()
            .with_dir(dir.path())
            .with_origin("https://app.test")
            .with_pool_size(1),
    )
    .await;

    let resp = get_response(
        &router,
        Request::get("/?depth=140").body(Body::empty()).unwrap(),
    )
    .await;
    let status = resp.status();
    let html = read_body_string(resp).await;
    assert_eq!(status, StatusCode::OK, "unexpected response: {html}");
    assert!(html.contains(r#"data-depth="140""#), "{html}");

    running.shutdown().await.expect("shutdown");

    let pool = QuickJsSsrPool::new_with_stack_mode(
        ssr_js.to_owned(),
        1,
        DEFAULT_MEMORY_LIMIT_BYTES,
        DEFAULT_DEBUG_STACK_LIMIT_BYTES,
        true,
    )
    .await
    .expect("large stack pool");
    assert!(pool.total_memory_bytes().await > 0);
    pool.reload(
        r#"export async function render() { return { status: 200, html: '<p>reloaded</p>' }; }"#
            .to_owned(),
    )
    .await
    .expect("reload on large stack thread");
    pool.shutdown().await;
}

#[test]
fn apply_cache_and_vary_headers_with_default_respects_precedence() {
    let default_cc = HeaderValue::from_static("public, max-age=60");

    let mut none_headers = HeaderMap::new();
    apply_cache_and_vary_headers_with_default(&mut none_headers, false, false, None);
    assert!(!none_headers.contains_key(CACHE_CONTROL));

    let mut anon_headers = HeaderMap::new();
    apply_cache_and_vary_headers_with_default(&mut anon_headers, true, false, Some(&default_cc));
    assert_eq!(anon_headers[CACHE_CONTROL], "public, max-age=60");
    assert_eq!(anon_headers[VARY], "Cookie");

    let mut explicit_headers = HeaderMap::new();
    explicit_headers.insert(
        CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=10"),
    );
    apply_cache_and_vary_headers_with_default(
        &mut explicit_headers,
        false,
        false,
        Some(&default_cc),
    );
    assert_eq!(explicit_headers[CACHE_CONTROL], "public, max-age=10");

    let mut private_headers = HeaderMap::new();
    private_headers.insert(
        CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=10"),
    );
    apply_cache_and_vary_headers_with_default(&mut private_headers, false, true, Some(&default_cc));
    assert_eq!(private_headers[CACHE_CONTROL], "private, no-store");
}

#[test]
fn config_validates_anonymous_cache_control_values() {
    let valid = WebSsrConfig::default()
        .with_anonymous_cache_control("public, max-age=60, stale-while-revalidate=30");
    assert!(valid.validate().is_ok());

    for invalid in [
        "",
        "   ",
        "public, max-age=60\r\nX-Evil: 1",
        "public\nmax-age=60",
        "public\0max-age=60",
        "public, 缓存=60",
    ] {
        let cfg = WebSsrConfig::default().with_anonymous_cache_control(invalid);
        assert!(
            cfg.validate().is_err(),
            "expected invalid anonymous_cache_control {invalid:?} to be rejected"
        );
    }
}

#[tokio::test]
async fn plugin_rejects_invalid_anonymous_cache_control_at_check_config() {
    let ssr_js = r#"export async function render() { return { status: 200, html: '<p>ok</p>' }; }"#;
    let dir = make_ssr_dir(ssr_js);
    let res = PluginHarness::new()
        .plugin(
            WebSsrPlugin::new()
                .with_dir(dir.path())
                .with_origin("https://app.test")
                .with_anonymous_cache_control("public\r\nX-Bad: 1"),
        )
        .boot_http(Router::new(), None)
        .await;
    assert!(res.is_err(), "expected invalid header value to fail boot");
}

#[tokio::test]
async fn anonymous_cache_control_applies_selectively_across_ssr_responses() {
    let ssr_js = r#"
        export async function render(req) {
            if (req.url.includes('/explicit')) {
                return {
                    status: 200,
                    html: '<p>explicit</p>',
                    headers: { 'cache-control': 'public, max-age=15' }
                };
            }
            if (req.url.includes('/cookie')) {
                __kxed_ssr_response(JSON.stringify({
                    setCookies: [{ name: 'ab', value: '1', path: '/' }]
                }));
                return { status: 200, html: '<p>cookie</p>' };
            }
            if (req.url.includes('/redirect')) {
                __kxed_ssr_response(JSON.stringify({ redirect: '/target' }));
                return { html: '' };
            }
            return { status: 200, html: '<p>anon</p>' };
        }
    "#;
    let dir = make_ssr_dir(ssr_js);

    let (mut unconfigured_running, unconfigured_router) = boot_web_ssr(
        WebSsrPlugin::new()
            .with_dir(dir.path())
            .with_origin("https://app.test")
            .with_pool_size(1),
    )
    .await;
    let default_resp = get_response(
        &unconfigured_router,
        Request::get("/").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(default_resp.status(), StatusCode::OK);
    assert!(!default_resp.headers().contains_key(CACHE_CONTROL));
    unconfigured_running.shutdown().await.expect("shutdown");

    let (mut running, router) = boot_web_ssr(
        WebSsrPlugin::new()
            .with_dir(dir.path())
            .with_origin("https://app.test")
            .with_pool_size(1)
            .with_anonymous_cache_control("public, max-age=60, s-maxage=300"),
    )
    .await;

    let anon_resp = get_response(&router, Request::get("/").body(Body::empty()).unwrap()).await;
    assert_eq!(anon_resp.status(), StatusCode::OK);
    assert_eq!(
        anon_resp.headers()[CACHE_CONTROL],
        "public, max-age=60, s-maxage=300"
    );

    let explicit_resp = get_response(
        &router,
        Request::get("/explicit").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(explicit_resp.status(), StatusCode::OK);
    assert_eq!(explicit_resp.headers()[CACHE_CONTROL], "public, max-age=15");

    let cookie_resp = get_response(
        &router,
        Request::get("/cookie").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(cookie_resp.status(), StatusCode::OK);
    assert!(cookie_resp.headers().contains_key(SET_COOKIE));
    assert_eq!(cookie_resp.headers()[CACHE_CONTROL], "private, no-store");

    let redir_resp = get_response(
        &router,
        Request::get("/redirect").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(redir_resp.status(), StatusCode::FOUND);
    assert_eq!(redir_resp.headers()[CACHE_CONTROL], "private, no-store");

    let rc = RequestContext::new("req-auth-cc", running.app_state());
    let id = Identity::new(GuardName::new("user").unwrap(), "u_99", "session").unwrap();
    rc.set_identity(Arc::new(id)).unwrap();
    let mut auth_req = Request::get("/").body(Body::empty()).unwrap();
    auth_req.extensions_mut().insert(rc);
    let auth_resp = get_response(&router, auth_req).await;
    assert_eq!(auth_resp.status(), StatusCode::OK);
    assert_eq!(auth_resp.headers()[CACHE_CONTROL], "private, no-store");

    running.shutdown().await.expect("shutdown");

    let mut cfg_running = PluginHarness::new()
        .config_override(
            "web_ssr.anonymous_cache_control",
            serde_json::json!("public, max-age=120"),
        )
        .plugin(
            WebSsrPlugin::new()
                .with_dir(dir.path())
                .with_origin("https://app.test")
                .with_pool_size(1),
        )
        .boot_http(Router::new(), None)
        .await
        .expect("boot with config anonymous_cache_control");
    let cfg_router = cfg_running.http().expect("http router");
    let cfg_resp = get_response(&cfg_router, Request::get("/").body(Body::empty()).unwrap()).await;
    assert_eq!(cfg_resp.status(), StatusCode::OK);
    assert_eq!(cfg_resp.headers()[CACHE_CONTROL], "public, max-age=120");
    cfg_running.shutdown().await.expect("shutdown");
}

/// 不用独立大栈线程时，脚本编译必须切到阻塞线程池，不得在当前 async 线程上执行。
#[tokio::test]
async fn starting_the_pool_does_not_compile_on_the_async_thread() {
    let caller = std::thread::current().id();
    let source = String::from("export async function render() { return {}; }");
    let pool = QuickJsSsrPool::new_with_stack_mode(source, 1, 64 << 20, 512 << 10, false)
        .await
        .unwrap();
    assert_ne!(
        pool.compile_thread_id(),
        caller,
        "SSR 脚本编译不应在调用 async 线程上运行"
    );
}
