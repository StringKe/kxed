use super::*;
use crate::web_ssr::WebSsrPlugin;
use crate::web_ssr::http_assets::is_content_hashed;
#[cfg(feature = "security")]
use crate::web_ssr::{SsrDocumentHook, SsrDocumentHookCtx, SsrDocumentHookSlot, SsrHookOutput};
#[cfg(feature = "security")]
use futures_util::future::BoxFuture;
#[cfg(feature = "security")]
use kxed_core::AppErr;
use kxed_core::http::header::{CACHE_CONTROL, ETAG, IF_NONE_MATCH};
#[cfg(feature = "security")]
use kxed_core::http::header::{CONTENT_SECURITY_POLICY, HOST};
use kxed_core::http::{Body, StatusCode};
use std::fs;
use std::path::Path;

const SIMPLE_SSR_JS: &str = r#"
    export async function render(req) {
        return { status: 200, html: `<main data-url="${req.url}">ok</main>` };
    }
"#;

#[cfg(feature = "security")]
struct ShellNonceHook;

#[cfg(feature = "security")]
impl SsrDocumentHook for ShellNonceHook {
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
        let nonce = ctx.csp_nonce.unwrap_or("missing").to_owned();
        Box::pin(async move {
            Ok(SsrHookOutput::html(format!(
                r#"<script nonce="{nonce}">window.__PWA=1;</script>"#
            )))
        })
    }
}

#[cfg(feature = "security")]
fn extract_attr(html: &str, marker: &str) -> String {
    let start = html.find(marker).expect("marker present") + marker.len();
    let end = html[start..].find('"').expect("closing quote");
    html[start..start + end].to_owned()
}

#[test]
fn content_hashed_detection_distinguishes_real_hashes_from_hyphenated_names() {
    for hashed in [
        "assets/app-1a2b3c4d.js",
        "assets/index-B7k2Q9xL.js",
        "assets/vendor-AbCdEfGh.css",
        "assets/chunk-a1b2c3d4.js.map",
        "assets/app.a1b2c3d4.js",
        "static/bundle.9f8e7d6c5b.js",
    ] {
        assert!(
            is_content_hashed(Path::new(hashed)),
            "expected hashed: {hashed}"
        );
    }
    for plain in [
        "assets/icon-192.png",
        "assets/apple-touch-icon.png",
        "assets/font-semibold.woff2",
        "assets/hero-background.webp",
        "assets/release-20261216.js",
        "assets/logo-dark.svg",
        "sw.js",
        "manifest.webmanifest",
    ] {
        assert!(
            !is_content_hashed(Path::new(plain)),
            "expected non-hashed: {plain}"
        );
    }
}

#[tokio::test]
async fn static_assets_emit_etag_honor_if_none_match_and_avoid_immutable_false_positives() {
    let dir = make_ssr_dir(SIMPLE_SSR_JS);
    fs::write(dir.path().join("web/assets/icon-192.png"), b"fake-png").unwrap();
    fs::write(dir.path().join("web/sw.js"), "self.skipWaiting();").unwrap();

    let (mut running, router) = boot_web_ssr(
        WebSsrPlugin::new()
            .with_dir(dir.path())
            .with_origin("https://fallback.test")
            .with_pool_size(1),
    )
    .await;

    let hashed = get_response(
        &router,
        Request::get("/assets/app-1a2b3c4d.js")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(hashed.status(), StatusCode::OK);
    assert_eq!(
        hashed.headers()[CACHE_CONTROL],
        "public, max-age=31536000, immutable"
    );
    let hashed_etag = hashed.headers()[ETAG].to_str().unwrap().to_owned();
    assert!(hashed_etag.starts_with('"') && hashed_etag.ends_with('"'));

    let icon = get_response(
        &router,
        Request::get("/assets/icon-192.png")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(icon.status(), StatusCode::OK);
    assert_eq!(icon.headers()[CACHE_CONTROL], "no-cache");
    let icon_etag = icon.headers()[ETAG].to_str().unwrap().to_owned();

    for cond in [
        icon_etag.as_str(),
        &format!("W/{icon_etag}"),
        &format!("\"other\", {icon_etag}"),
        "*",
    ] {
        let reval = get_response(
            &router,
            Request::get("/assets/icon-192.png")
                .header(IF_NONE_MATCH, cond)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(reval.status(), StatusCode::NOT_MODIFIED, "{cond}");
        assert_eq!(reval.headers()[ETAG], icon_etag.as_str());
        assert_eq!(reval.headers()[CACHE_CONTROL], "no-cache");
        assert!(read_body_string(reval).await.is_empty());
    }

    let miss = get_response(
        &router,
        Request::get("/assets/icon-192.png")
            .header(IF_NONE_MATCH, "\"different\"")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(miss.status(), StatusCode::OK);
    assert_eq!(read_body_string(miss).await, "fake-png");

    running.shutdown().await.expect("shutdown");
}

#[cfg(feature = "security")]
#[tokio::test]
async fn web_ssr_with_security_plugin_auto_exempts_static_assets_and_inherits_csp() {
    use crate::security::{CspPreset, SecurityPlugin};
    use kxed_core::http::get;
    use kxed_core::http::header::{ACCESS_CONTROL_ALLOW_ORIGIN, ORIGIN, VARY};
    use kxed_web_site::SitePolicy;

    let dir = make_ssr_dir(SIMPLE_SSR_JS);
    fs::create_dir_all(dir.path().join("web/icons")).unwrap();
    fs::write(dir.path().join("web/icons/icon-192.png"), b"icon").unwrap();
    fs::write(dir.path().join("web/sw.js"), "self.skipWaiting();").unwrap();

    let mut running = PluginHarness::new()
        .config_override(
            "security.cors.allow_origins",
            serde_json::json!(["https://partner.example"]),
        )
        .plugin(SecurityPlugin::new().with_csp_preset(CspPreset::Ssr))
        .plugin(
            WebSsrPlugin::new()
                .with_dir(dir.path())
                .with_origin("https://app.example")
                .with_pool_size(1)
                .with_unrendered_routes(["/login"])
                .unwrap()
                .with_document_hook(ShellNonceHook)
                .with_csp_nonce_header(true),
        )
        .boot_http(
            Router::new().route("/api/ping", get(|| async { "pong" })),
            None,
        )
        .await
        .expect("boot SecurityPlugin + WebSsrPlugin");
    let router = running.http().expect("http router");

    for exempt in [
        "/assets/app-1a2b3c4d.js",
        "/icons/icon-192.png",
        "/sw.js",
        "/manifest.webmanifest",
    ] {
        let resp = get_response(
            &router,
            Request::get(exempt)
                .header(ORIGIN, "https://partner.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::OK, "{exempt}");
        assert!(
            !resp.headers().contains_key(VARY),
            "{exempt} should not emit Vary: Origin"
        );
        assert!(
            !resp.headers().contains_key(ACCESS_CONTROL_ALLOW_ORIGIN),
            "{exempt} should bypass CORS"
        );
    }

    let api = get_response(
        &router,
        Request::get("/api/ping")
            .header(ORIGIN, "https://partner.example")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(api.status(), StatusCode::OK);
    assert!(api.headers().contains_key(VARY));
    assert_eq!(
        api.headers()[ACCESS_CONTROL_ALLOW_ORIGIN],
        "https://partner.example"
    );

    let mut login_req = Request::get("/login")
        .header(HOST, "game.example")
        .body(Body::empty())
        .unwrap();
    login_req.extensions_mut().insert(std::sync::Arc::new(
        SitePolicy::new().with_frame_ancestors(["https://embed.example"]),
    ));
    let login = get_response(&router, login_req).await;
    assert_eq!(login.status(), StatusCode::OK);
    let csp = login.headers()[CONTENT_SECURITY_POLICY]
        .to_str()
        .unwrap()
        .to_owned();
    let html = read_body_string(login).await;
    let nonce = extract_attr(&html, r#"<script nonce=""#);
    assert!(
        csp.contains(&format!("script-src 'self' 'nonce-{nonce}'")),
        "{csp}"
    );
    assert!(
        csp.contains("frame-ancestors 'self' https://embed.example"),
        "{csp}"
    );

    running.shutdown().await.expect("shutdown");
}
