use super::{service_worker_response, ManifestIcon, WebManifest};
use axum::body::to_bytes;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, ETAG};
use axum::http::StatusCode;
use axum::response::IntoResponse;

#[tokio::test]
async fn web_manifest_serializes_fields_with_manifest_content_type_and_etag() {
    let manifest = WebManifest::new("Kxed App")
        .short_name("Kxed")
        .start_url("/")
        .display("standalone")
        .background_color("#ffffff")
        .theme_color("#111827")
        .lang("zh-CN")
        .dir("ltr")
        .scope("/")
        .icon(
            ManifestIcon::new("/static/icon-192.png")
                .sizes("192x192")
                .media_type("image/png")
                .purpose("any maskable"),
        );

    let first = manifest.clone().into_response();
    let second = manifest.into_response();
    assert_eq!(first.status(), StatusCode::OK);
    assert_eq!(
        first.headers()[CONTENT_TYPE],
        "application/manifest+json; charset=utf-8"
    );
    let etag = first.headers()[ETAG].to_str().expect("etag header");
    assert!(etag.starts_with("W/\""), "{etag}");
    assert_eq!(first.headers()[ETAG], second.headers()[ETAG]);

    let body = to_bytes(first.into_body(), 64 * 1024).await.expect("body");
    let json: serde_json::Value = serde_json::from_slice(&body).expect("valid json");
    assert_eq!(json["name"], "Kxed App");
    assert_eq!(json["short_name"], "Kxed");
    assert_eq!(json["start_url"], "/");
    assert_eq!(json["display"], "standalone");
    assert_eq!(json["background_color"], "#ffffff");
    assert_eq!(json["theme_color"], "#111827");
    assert_eq!(json["lang"], "zh-CN");
    assert_eq!(json["dir"], "ltr");
    assert_eq!(json["scope"], "/");
    assert_eq!(json["icons"][0]["src"], "/static/icon-192.png");
    assert_eq!(json["icons"][0]["sizes"], "192x192");
    assert_eq!(json["icons"][0]["type"], "image/png");
    assert_eq!(json["icons"][0]["purpose"], "any maskable");
}

#[tokio::test]
async fn service_worker_response_sets_js_content_type_no_cache_and_optional_scope() {
    let with_scope =
        service_worker_response("self.addEventListener('fetch', () => {});", Some("/"));
    assert_eq!(with_scope.status(), StatusCode::OK);
    assert_eq!(
        with_scope.headers()[CONTENT_TYPE],
        "application/javascript; charset=utf-8"
    );
    assert_eq!(with_scope.headers()[CACHE_CONTROL], "no-cache");
    assert_eq!(with_scope.headers()["service-worker-allowed"], "/");
    let body = to_bytes(with_scope.into_body(), 1024).await.expect("body");
    assert_eq!(body, "self.addEventListener('fetch', () => {});");

    let without_scope = service_worker_response("/* sw */", None);
    assert_eq!(without_scope.status(), StatusCode::OK);
    assert!(without_scope
        .headers()
        .get("service-worker-allowed")
        .is_none());
}
