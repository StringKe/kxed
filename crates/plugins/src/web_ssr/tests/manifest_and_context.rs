use super::{get_response, make_ssr_dir, read_body_string};
use crate::web_ssr::{WebSsrPlugin, verify_dist_artifacts};
use kxed_core::http::{Body, Request, Router, StatusCode};
use kxed_core::testing::PluginHarness;
use std::fs;

#[tokio::test]
async fn custom_ssr_entry_in_manifest_boots_and_renders() {
    let dir = make_ssr_dir("export function render() { return { html: '<p>custom-entry</p>' } }");
    let server = dir.path().join("server");
    fs::rename(server.join("ssr.js"), server.join("entry.js")).unwrap();
    let manifest_path = server.join("build-id");
    let body = fs::read_to_string(&manifest_path)
        .unwrap()
        .replace("server/ssr.js", "server/entry.js");
    fs::write(&manifest_path, body).unwrap();

    let verified = verify_dist_artifacts(dir.path()).expect("manifest entry should verify");
    assert_eq!(verified.ssr_entry.to_string_lossy(), "server/entry.js");

    let mut running = PluginHarness::new()
        .plugin(
            WebSsrPlugin::new()
                .with_dir(dir.path())
                .with_origin("https://app.test")
                .with_pool_size(1),
        )
        .boot_http(Router::new(), None)
        .await
        .expect("WebSsrPlugin should boot with manifest-declared entry.js");
    let router = running.http().unwrap();
    let resp = get_response(&router, Request::get("/").body(Body::empty()).unwrap()).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let html = read_body_string(resp).await;
    assert!(html.contains("<p>custom-entry</p>"), "{html}");
    running.shutdown().await.unwrap();
}

#[test]
fn manifest_rejects_unsafe_ssr_entry_path() {
    let dir = make_ssr_dir("export function render() { return { html: '<p>hi</p>' } }");
    let manifest_path = dir.path().join("server/build-id");
    let mut json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&manifest_path).unwrap()).unwrap();
    json["entry"] = serde_json::Value::String("../web/index.html".to_owned());
    fs::write(&manifest_path, json.to_string()).unwrap();

    let err = verify_dist_artifacts(dir.path()).unwrap_err();
    assert!(
        err.to_string().contains("unsafe SSR entry path"),
        "unexpected error: {err}"
    );
}

#[cfg(all(feature = "i18n", feature = "inspect"))]
#[tokio::test]
async fn ssr_matches_request_language_query_and_inspect_does_not_inject_debug_bar() {
    use crate::i18n::{I18nPlugin, RequestLanguage};
    use crate::inspect::InspectPlugin;
    use kxed_core::RequestContext;
    use kxed_core::http::extract::FromRequestParts;

    for enabled in [false, true] {
        let dir = make_ssr_dir(
            r#"export async function render(req) { return { status: 200, html: '<html><head></head><body>language=' + req.context.locale + '</body></html>' } }"#,
        );
        let mut running = PluginHarness::new()
            .config_override("inspect.enabled", enabled)
            .plugin(InspectPlugin::new())
            .plugin(
                I18nPlugin::with_locales("en", ["en", "zh-CN"])
                    .with_bundle("en", "hello = Hello\n")
                    .with_bundle("zh-CN", "hello = 你好\n"),
            )
            .plugin(
                WebSsrPlugin::new()
                    .with_dir(dir.path())
                    .with_origin("https://app.test")
                    .with_pool_size(1),
            )
            .boot_http(Router::new(), None)
            .await
            .unwrap();
        let router = running.http().unwrap();

        for (path, expected) in [("/", "en"), ("/?locale=zh-CN", "zh-CN")] {
            let (mut parts, _) = Request::get(path).body(()).unwrap().into_parts();
            parts
                .extensions
                .insert(RequestContext::new("req-f22", running.app_state()));
            let language = RequestLanguage::from_request_parts(&mut parts, &())
                .await
                .unwrap();
            assert_eq!(language.locale().as_str(), expected);

            let result =
                get_response(&router, Request::get(path).body(Body::empty()).unwrap()).await;
            assert_eq!(result.status(), StatusCode::OK);
            let html = read_body_string(result).await;
            assert!(
                html.contains(&format!("language={expected}")),
                "inspect={enabled} path={path} html={html}"
            );
            assert!(
                !html.contains("kxed-debug-root"),
                "Inspect alone must not inject debug root: {html}"
            );
            assert!(
                !html.contains("/inspect/assets/kxed-debug.js"),
                "Inspect alone must not inject debug script: {html}"
            );
        }
        running.shutdown().await.unwrap();
    }
}
