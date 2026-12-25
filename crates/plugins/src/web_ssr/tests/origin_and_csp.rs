use super::*;
use crate::web_ssr::csp::inject_csp_nonce;
use crate::web_ssr::{
    SsrDocumentHook, SsrDocumentHookCtx, SsrDocumentHookSlot, SsrHookOutput, WebSsrPlugin,
};
use futures_util::future::BoxFuture;
use kxed_core::http::header::{ACCEPT, CACHE_CONTROL, CONTENT_SECURITY_POLICY, HOST, LOCATION};
use kxed_core::http::{Body, StatusCode};
use kxed_core::{AppErr, RequestScheme, TrustedForwardedHost};
use std::time::Duration;

const ORIGIN_SSR_JS: &str = r#"
    export async function render(req) {
        if (req.url.includes('/explode')) {
            throw new Error('ssr boom');
        }
        if (req.url.includes('/redir-same')) {
            const origin = new URL(req.url).origin;
            __kxed_ssr_response(JSON.stringify({ redirect: origin + '/welcome' }));
            return { html: '' };
        }
        if (req.url.includes('/redir-fallback')) {
            __kxed_ssr_response(JSON.stringify({ redirect: 'https://fallback.test/welcome' }));
            return { html: '' };
        }
        return { status: 200, html: `<main data-url="${req.url}">ok</main>` };
    }
"#;

struct PlainHeadHook;

impl SsrDocumentHook for PlainHeadHook {
    fn slot(&self) -> SsrDocumentHookSlot {
        SsrDocumentHookSlot::HeadEnd
    }

    fn render<'a>(
        &'a self,
        _ctx: &'a SsrDocumentHookCtx<'a>,
    ) -> BoxFuture<'a, Result<SsrHookOutput, AppErr>> {
        Box::pin(async { Ok(SsrHookOutput::html(r#"<meta name="ssr-only" content="1">"#)) })
    }
}

struct ShellMetaHook;

impl SsrDocumentHook for ShellMetaHook {
    fn slot(&self) -> SsrDocumentHookSlot {
        SsrDocumentHookSlot::HeadEnd
    }

    fn apply_to_unrendered(&self) -> bool {
        true
    }

    fn render<'a>(
        &'a self,
        ctx: &'a SsrDocumentHookCtx<'a>,
    ) -> BoxFuture<'a, Result<SsrHookOutput, AppErr>> {
        let url = ctx.url.to_owned();
        let nonce = ctx.csp_nonce.unwrap_or("missing").to_owned();
        Box::pin(async move {
            Ok(SsrHookOutput::html(format!(
                r##"<meta name="theme-color" content="#0f172a"><meta name="hook-url" content="{url}"><script nonce="{nonce}">window.__BOOT=1;</script>"##
            )))
        })
    }
}

struct WrappedHtmlAttrHook;

impl SsrDocumentHook for WrappedHtmlAttrHook {
    fn slot(&self) -> SsrDocumentHookSlot {
        SsrDocumentHookSlot::HtmlAttrs
    }

    fn render<'a>(
        &'a self,
        _ctx: &'a SsrDocumentHookCtx<'a>,
    ) -> BoxFuture<'a, Result<SsrHookOutput, AppErr>> {
        Box::pin(async {
            Ok(SsrHookOutput::attrs([(
                "data-shell-hook".to_owned(),
                "active".to_owned(),
            )]))
        })
    }
}

fn extract_attr(html: &str, marker: &str) -> String {
    let start = html.find(marker).expect("marker present") + marker.len();
    let end = html[start..].find('"').expect("closing quote");
    html[start..start + end].to_owned()
}

#[test]
fn inject_csp_nonce_handles_script_src_default_src_and_placeholders() {
    let with_script = inject_csp_nonce(
        "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'",
        "abc123",
    );
    assert_eq!(
        with_script,
        "default-src 'self'; script-src 'self' 'nonce-abc123'; style-src 'self' 'unsafe-inline'"
    );

    let default_only = inject_csp_nonce("default-src 'self' https://cdn.test; img-src data:", "n1");
    assert_eq!(
        default_only,
        "default-src 'self' https://cdn.test; img-src data:; script-src 'self' https://cdn.test 'nonce-n1'"
    );

    let strict_none = inject_csp_nonce("default-src 'none'; frame-ancestors 'none'", "n2");
    assert_eq!(
        strict_none,
        "default-src 'none'; frame-ancestors 'none'; script-src 'nonce-n2'"
    );

    let placeholder = inject_csp_nonce(
        "default-src 'self'; script-src 'self' 'nonce-{nonce}'; style-src 'self' 'nonce-{nonce}'",
        "n3",
    );
    assert_eq!(
        placeholder,
        "default-src 'self'; script-src 'self' 'nonce-n3'; style-src 'self' 'nonce-n3'"
    );
}

#[tokio::test]
async fn dynamic_request_origin_applies_to_render_url_and_same_origin_redirect() {
    let dir = make_ssr_dir(ORIGIN_SSR_JS);
    let (mut running, router) = boot_web_ssr(
        WebSsrPlugin::new()
            .with_dir(dir.path())
            .with_origin("https://fallback.test")
            .with_pool_size(1),
    )
    .await;

    let fallback_resp =
        get_response(&router, Request::get("/home").body(Body::empty()).unwrap()).await;
    assert_eq!(fallback_resp.status(), StatusCode::OK);
    assert!(
        read_body_string(fallback_resp)
            .await
            .contains("data-url=\"https://fallback.test/home\"")
    );

    let mut host_req = Request::get("/home")
        .header(HOST, "brand-b.example")
        .body(Body::empty())
        .unwrap();
    host_req.extensions_mut().insert(RequestScheme::Https);
    let host_resp = get_response(&router, host_req).await;
    assert_eq!(host_resp.status(), StatusCode::OK);
    assert!(
        read_body_string(host_resp)
            .await
            .contains("data-url=\"https://brand-b.example/home\"")
    );

    let mut fwd_req = Request::get("/redir-same")
        .header(HOST, "internal.local")
        .body(Body::empty())
        .unwrap();
    let mut fwd_headers = kxed_core::http::HeaderMap::new();
    fwd_headers.insert("x-forwarded-host", "edge.example".parse().unwrap());
    let trusted = TrustedForwardedHost::from_headers(&fwd_headers)
        .unwrap()
        .unwrap();
    fwd_req.extensions_mut().insert(RequestScheme::Https);
    fwd_req.extensions_mut().insert(trusted);
    let redir_ok = get_response(&router, fwd_req).await;
    assert_eq!(redir_ok.status(), StatusCode::FOUND);
    assert_eq!(redir_ok.headers()[LOCATION], "https://edge.example/welcome");

    let mut cross_req = Request::get("/redir-fallback")
        .header(HOST, "brand-b.example")
        .body(Body::empty())
        .unwrap();
    cross_req.extensions_mut().insert(RequestScheme::Https);
    let redir_denied = get_response(&router, cross_req).await;
    assert_eq!(redir_denied.status(), StatusCode::INTERNAL_SERVER_ERROR);

    running.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn unrendered_routes_and_fallback_shells_run_opted_in_hooks_and_emit_csp_nonce_header() {
    let dir = make_ssr_dir(ORIGIN_SSR_JS);
    let (mut running, router) = boot_web_ssr(
        WebSsrPlugin::new()
            .with_dir(dir.path())
            .with_origin("https://fallback.test")
            .with_pool_size(1)
            .with_limits(1, Duration::from_secs(2))
            .unwrap()
            .with_unrendered_routes(["/me", "/login"])
            .unwrap()
            .with_document_hook(PlainHeadHook)
            .with_document_hook(ShellMetaHook)
            .with_unrendered_document_hook(WrappedHtmlAttrHook)
            .with_csp_nonce_header(true),
    )
    .await;

    let mut me_req = Request::get("/me")
        .header(HOST, "pwa.example")
        .body(Body::empty())
        .unwrap();
    me_req.extensions_mut().insert(RequestScheme::Https);
    let me_resp = get_response(&router, me_req).await;
    assert_eq!(me_resp.status(), StatusCode::OK);
    assert_eq!(me_resp.headers()[CACHE_CONTROL], "no-cache");
    let me_csp = me_resp.headers()[CONTENT_SECURITY_POLICY]
        .to_str()
        .unwrap()
        .to_owned();
    let me_html = read_body_string(me_resp).await;
    assert!(!me_html.contains("ssr-only"), "{me_html}");
    assert!(!me_html.contains("__KXED_DATA__"), "{me_html}");
    assert!(me_html.contains(r#"data-shell-hook="active""#), "{me_html}");
    assert!(
        me_html.contains(r#"content="https://pwa.example/me""#),
        "{me_html}"
    );
    let me_nonce = extract_attr(&me_html, r#"<script nonce=""#);
    assert!(me_csp.contains(&format!("'nonce-{me_nonce}'")), "{me_csp}");

    let second_me =
        get_response(&router, Request::get("/login").body(Body::empty()).unwrap()).await;
    let second_nonce = extract_attr(&read_body_string(second_me).await, r#"<script nonce=""#);
    assert_ne!(me_nonce, second_nonce);

    let ssr_resp = get_response(&router, Request::get("/").body(Body::empty()).unwrap()).await;
    assert_eq!(ssr_resp.status(), StatusCode::OK);
    let ssr_csp = ssr_resp.headers()[CONTENT_SECURITY_POLICY]
        .to_str()
        .unwrap()
        .to_owned();
    let ssr_html = read_body_string(ssr_resp).await;
    assert!(ssr_html.contains("ssr-only"), "{ssr_html}");
    let ssr_nonce = extract_attr(
        &ssr_html,
        r#"<script id="__KXED_DATA__" type="application/json" nonce=""#,
    );
    assert!(
        ssr_csp.contains(&format!("'nonce-{ssr_nonce}'")),
        "{ssr_csp}"
    );

    let degrade_resp = get_response(
        &router,
        Request::get("/explode")
            .header(ACCEPT, "text/html")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(degrade_resp.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(degrade_resp.headers()[CACHE_CONTROL], "no-store");
    let degrade_csp = degrade_resp.headers()[CONTENT_SECURITY_POLICY]
        .to_str()
        .unwrap()
        .to_owned();
    let degrade_html = read_body_string(degrade_resp).await;
    let degrade_nonce = extract_attr(&degrade_html, r#"<script nonce=""#);
    assert!(
        degrade_csp.contains(&format!("'nonce-{degrade_nonce}'")),
        "{degrade_csp}"
    );

    running.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn csp_nonce_config_fields_take_effect_and_reject_invalid_policy() {
    let dir = make_ssr_dir(ORIGIN_SSR_JS);
    let mut running = PluginHarness::new()
        .config_override("web_ssr.csp_nonce_header", true)
        .config_override(
            "web_ssr.csp_policy",
            "default-src 'self'; script-src 'self' 'nonce-{nonce}'",
        )
        .plugin(
            WebSsrPlugin::new()
                .with_dir(dir.path())
                .with_origin("https://fallback.test")
                .with_pool_size(1),
        )
        .boot_http(Router::new(), None)
        .await
        .expect("boot with csp_nonce_header config");
    let router = running.http().expect("http router");

    let resp = get_response(&router, Request::get("/").body(Body::empty()).unwrap()).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let csp = resp.headers()[CONTENT_SECURITY_POLICY]
        .to_str()
        .unwrap()
        .to_owned();
    let html = read_body_string(resp).await;
    let nonce = extract_attr(
        &html,
        r#"<script id="__KXED_DATA__" type="application/json" nonce=""#,
    );
    assert_eq!(
        csp,
        format!("default-src 'self'; script-src 'self' 'nonce-{nonce}'")
    );
    running.shutdown().await.expect("shutdown");

    let failed = PluginHarness::new()
        .config_override("web_ssr.csp_policy", "bad\r\nheader")
        .plugin(
            WebSsrPlugin::new()
                .with_dir(dir.path())
                .with_origin("https://fallback.test"),
        )
        .boot_http(Router::new(), None)
        .await;
    assert!(failed.is_err(), "CRLF in csp_policy must fail boot");
}
