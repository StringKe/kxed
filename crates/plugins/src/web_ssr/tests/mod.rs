use crate::web_ssr::{WebSsrPlugin, sha256_hex};
use axum::Router;
use axum::body::to_bytes;
use axum::http::Request;
use axum::response::Response;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use std::fs;
use tempfile::TempDir;
use tower::ServiceExt;

mod bench;
mod bridge;
mod cookie;
#[cfg(feature = "session")]
mod csrf;
mod degrade;
mod diagnostics;
mod integration_fixes;
mod intl;
mod microtask_drain;
mod origin_and_csp;
mod rejections;
mod render;
mod runtime;
mod sandbox;
mod security_regressions;
mod smoke;
mod stack_and_cache;
mod static_assets;
mod timers;

pub(crate) const BASE_INDEX_HTML: &str = r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><title>Test SSR</title></head><body><div id="app"></div></body></html>"#;

pub(crate) fn make_ssr_dir(ssr_js: &str) -> TempDir {
    make_ssr_dir_with_index(ssr_js, BASE_INDEX_HTML)
}

pub(crate) fn make_ssr_dir_with_index(ssr_js: &str, index_html: &str) -> TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::create_dir_all(dir.path().join("web/assets")).expect("create web/assets");
    fs::create_dir_all(dir.path().join("server")).expect("create server");
    fs::write(dir.path().join("web/index.html"), index_html).expect("write index.html");
    fs::write(
        dir.path().join("web/assets/app-1a2b3c4d.js"),
        "console.log('hydrated');",
    )
    .expect("write hashed asset");
    fs::write(
        dir.path().join("web/manifest.webmanifest"),
        r#"{"name":"Test"}"#,
    )
    .expect("write manifest");
    fs::write(dir.path().join("server/ssr.js"), ssr_js).expect("write ssr.js");

    let ssr_sha = sha256_hex(ssr_js.as_bytes());
    let index_sha = sha256_hex(index_html.as_bytes());
    let build_id_json = serde_json::json!({
        "buildId": &ssr_sha[..16],
        "ssrSha256": ssr_sha,
        "files": {
            "server/ssr.js": sha256_hex(ssr_js.as_bytes()),
            "web/index.html": index_sha,
        }
    });
    fs::write(
        dir.path().join("server/build-id"),
        build_id_json.to_string(),
    )
    .expect("write build-id");
    dir
}

pub(crate) async fn boot_web_ssr(plugin: WebSsrPlugin) -> (RunningPluginHarness, Router) {
    let running = PluginHarness::new()
        .plugin(plugin)
        .boot_http(Router::new(), None)
        .await
        .expect("boot WebSsrPlugin");
    let router = running.http().expect("http router");
    (running, router)
}

pub(crate) async fn get_response(router: &Router, req: Request<axum::body::Body>) -> Response {
    router.clone().oneshot(req).await.expect("oneshot response")
}

pub(crate) async fn read_body_string(resp: Response) -> String {
    let bytes = to_bytes(resp.into_body(), 2 * 1024 * 1024)
        .await
        .expect("read body");
    String::from_utf8(bytes.to_vec()).expect("utf8 body")
}
