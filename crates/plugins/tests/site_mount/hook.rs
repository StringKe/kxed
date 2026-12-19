use super::support::*;
use axum::http::{Method, StatusCode};
use kxed_core::AppErr;
use kxed_plugins::site_mount::{SiteMountArtifact, SiteMountHtmlRequest, SiteMountRegistry};
use std::sync::{Arc, Mutex};

const INDEX: &[u8] = b"<html>home <!--ws:state--></html>";
const EN_INDEX: &[u8] = b"<html>en <!--ws:state--></html>";
const NOT_FOUND: &[u8] = b"<html>lost <!--ws:state--></html>";
const SCRIPT: &[u8] = b"const marker = '<!--ws:state-->';";

fn demo_files() -> Vec<(&'static str, &'static [u8])> {
    vec![
        ("index.html", INDEX),
        ("en/index.html", EN_INDEX),
        ("404.html", NOT_FOUND),
        ("assets/app-abc123.js", SCRIPT),
    ]
}

#[tokio::test]
async fn html_hook_replaces_placeholders_and_etag_matches_output() {
    let (stores, _store_dir) = local_stores();
    put_site(&stores, "sites/demo", "v1", &demo_files()).await;
    let registry = SiteMountRegistry::new();
    registry
        .set(
            "demo.test",
            SiteMountArtifact::new("sites/demo", "v1").unwrap(),
        )
        .unwrap();
    let seen = Arc::new(Mutex::new(Vec::<(String, String, String)>::new()));
    let hook_seen = seen.clone();
    let hook = move |request: SiteMountHtmlRequest| {
        let seen = hook_seen.clone();
        async move {
            let tag = request
                .headers
                .get("x-request-tag")
                .and_then(|value| value.to_str().ok())
                .unwrap_or("")
                .to_owned();
            seen.lock()
                .unwrap()
                .push((request.host.clone(), request.path.clone(), tag.clone()));
            let rendered = request.html.replace(
                "<!--ws:state-->",
                &format!("{}|{}|{tag}", request.host, request.path),
            );
            Ok::<String, AppErr>(rendered)
        }
    };
    let cache = tempfile::tempdir().unwrap();
    let plugin = site_plugin(&registry, &cache).with_html_hook(hook);
    let mut running = boot(stores, plugin, axum::Router::new()).await;
    let http = running.http().unwrap();

    let (status, headers, body) = send(
        &http,
        Method::GET,
        "/",
        Some("demo.test"),
        &[("x-request-tag", "abc")],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, b"<html>home demo.test|/|abc</html>");
    assert_eq!(
        header(&headers, "etag"),
        format!("\"{}\"", sha256_hex(&body))
    );
    assert_eq!(
        header(&headers, "content-length"),
        body.len().to_string().as_str()
    );
    assert_eq!(
        seen.lock().unwrap().last().unwrap(),
        &("demo.test".to_owned(), "/".to_owned(), "abc".to_owned())
    );

    let (status, _, body) = send(&http, Method::GET, "/en/", Some("demo.test"), &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, b"<html>en demo.test|/en/|</html>");
    assert_eq!(
        seen.lock().unwrap().last().unwrap(),
        &("demo.test".to_owned(), "/en/".to_owned(), String::new())
    );

    let (status, headers, body) = send(
        &http,
        Method::GET,
        "/missing",
        Some("demo.test"),
        &[("x-request-tag", "gone")],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body, b"<html>lost demo.test|/missing|gone</html>");
    assert_eq!(header(&headers, "content-type"), "text/html; charset=utf-8");
    assert_eq!(
        header(&headers, "etag"),
        format!("\"{}\"", sha256_hex(&body))
    );

    let calls = seen.lock().unwrap().len();
    let (status, _, body) = send(
        &http,
        Method::GET,
        "/assets/app-abc123.js",
        Some("demo.test"),
        &[("x-request-tag", "ignored")],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, SCRIPT);
    assert_eq!(seen.lock().unwrap().len(), calls);

    let (status, headers, body) = send(
        &http,
        Method::HEAD,
        "/",
        Some("demo.test"),
        &[("x-request-tag", "head")],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.is_empty());
    let expected = b"<html>home demo.test|/|head</html>";
    assert_eq!(
        header(&headers, "etag"),
        format!("\"{}\"", sha256_hex(expected))
    );
    assert_eq!(
        header(&headers, "content-length"),
        expected.len().to_string().as_str()
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn html_without_hook_is_served_verbatim() {
    let (stores, _store_dir) = local_stores();
    put_site(&stores, "sites/demo", "v1", &demo_files()).await;
    let registry = SiteMountRegistry::new();
    registry
        .set(
            "demo.test",
            SiteMountArtifact::new("sites/demo", "v1").unwrap(),
        )
        .unwrap();
    let cache = tempfile::tempdir().unwrap();
    let mut running = boot(stores, site_plugin(&registry, &cache), axum::Router::new()).await;
    let http = running.http().unwrap();

    let (status, _, body) = send(&http, Method::GET, "/", Some("demo.test"), &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, INDEX);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn html_hook_error_becomes_error_response() {
    let (stores, _store_dir) = local_stores();
    put_site(&stores, "sites/demo", "v1", &demo_files()).await;
    let registry = SiteMountRegistry::new();
    registry
        .set(
            "demo.test",
            SiteMountArtifact::new("sites/demo", "v1").unwrap(),
        )
        .unwrap();
    let hook = |_request: SiteMountHtmlRequest| async move {
        Err::<String, AppErr>(AppErr::bad_request("hook failed"))
    };
    let cache = tempfile::tempdir().unwrap();
    let plugin = site_plugin(&registry, &cache).with_html_hook(hook);
    let mut running = boot(stores, plugin, axum::Router::new()).await;
    let http = running.http().unwrap();

    let (status, _, body) = send(&http, Method::GET, "/", Some("demo.test"), &[]).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(value["message"], "hook failed");
    running.shutdown().await.unwrap();
}
