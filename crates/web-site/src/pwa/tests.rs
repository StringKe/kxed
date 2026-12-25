use super::{
    ManifestIcon, ManifestRelatedApplication, ManifestScreenshot, ManifestShortcut, WebManifest,
    service_worker_response,
};
use kxed_core::http::header::{CACHE_CONTROL, CONTENT_TYPE, ETAG};
use kxed_core::http::response::IntoResponse;
use kxed_core::http::{StatusCode, to_bytes};

#[tokio::test]
async fn web_manifest_serializes_fields_with_manifest_content_type_no_cache_and_etag() {
    let manifest = WebManifest::new("Kxed App")
        .id("/?app=kxed")
        .short_name("Kxed")
        .description("Offline-ready web app")
        .start_url("/")
        .display("standalone")
        .orientation("portrait")
        .background_color("#ffffff")
        .theme_color("#111827")
        .lang("zh-CN")
        .dir("ltr")
        .scope("/")
        .categories(["games", "entertainment"])
        .icon(
            ManifestIcon::new("/static/icon-192.png")
                .sizes("192x192")
                .media_type("image/png")
                .purpose("any maskable"),
        )
        .shortcut(
            ManifestShortcut::new("Lobby", "/lobby")
                .short_name("Play")
                .description("Open game lobby")
                .icon(ManifestIcon::new("/static/shortcut-96.png").sizes("96x96")),
        )
        .screenshot(
            ManifestScreenshot::new("/static/shot-wide.png")
                .sizes("1280x720")
                .media_type("image/png")
                .form_factor("wide")
                .label("Desktop lobby"),
        )
        .prefer_related_applications(false)
        .related_application(
            ManifestRelatedApplication::new("play")
                .url("https://play.google.com/store/apps/details?id=app.kxed")
                .id("app.kxed"),
        );

    let first = manifest.clone().into_response();
    let second = manifest.into_response();
    assert_eq!(first.status(), StatusCode::OK);
    assert_eq!(
        first.headers()[CONTENT_TYPE],
        "application/manifest+json; charset=utf-8"
    );
    assert_eq!(first.headers()[CACHE_CONTROL], "no-cache");
    let etag = first.headers()[ETAG].to_str().expect("etag header");
    assert!(etag.starts_with("W/\""), "{etag}");
    assert_eq!(first.headers()[ETAG], second.headers()[ETAG]);

    let body = to_bytes(first.into_body(), 64 * 1024).await.expect("body");
    let json: serde_json::Value = serde_json::from_slice(&body).expect("valid json");
    assert_eq!(json["id"], "/?app=kxed");
    assert_eq!(json["name"], "Kxed App");
    assert_eq!(json["short_name"], "Kxed");
    assert_eq!(json["description"], "Offline-ready web app");
    assert_eq!(json["start_url"], "/");
    assert_eq!(json["display"], "standalone");
    assert_eq!(json["orientation"], "portrait");
    assert_eq!(json["background_color"], "#ffffff");
    assert_eq!(json["theme_color"], "#111827");
    assert_eq!(json["lang"], "zh-CN");
    assert_eq!(json["dir"], "ltr");
    assert_eq!(json["scope"], "/");
    assert_eq!(
        json["categories"],
        serde_json::json!(["games", "entertainment"])
    );
    assert_eq!(json["icons"][0]["src"], "/static/icon-192.png");
    assert_eq!(json["icons"][0]["sizes"], "192x192");
    assert_eq!(json["icons"][0]["type"], "image/png");
    assert_eq!(json["icons"][0]["purpose"], "any maskable");
    assert_eq!(json["shortcuts"][0]["name"], "Lobby");
    assert_eq!(json["shortcuts"][0]["url"], "/lobby");
    assert_eq!(json["shortcuts"][0]["short_name"], "Play");
    assert_eq!(json["shortcuts"][0]["description"], "Open game lobby");
    assert_eq!(
        json["shortcuts"][0]["icons"][0]["src"],
        "/static/shortcut-96.png"
    );
    assert_eq!(json["screenshots"][0]["src"], "/static/shot-wide.png");
    assert_eq!(json["screenshots"][0]["sizes"], "1280x720");
    assert_eq!(json["screenshots"][0]["type"], "image/png");
    assert_eq!(json["screenshots"][0]["form_factor"], "wide");
    assert_eq!(json["screenshots"][0]["label"], "Desktop lobby");
    assert_eq!(json["prefer_related_applications"], false);
    assert_eq!(json["related_applications"][0]["platform"], "play");
    assert_eq!(json["related_applications"][0]["id"], "app.kxed");

    let minimal = WebManifest::new("Minimal").into_response();
    let minimal_body = to_bytes(minimal.into_body(), 1024).await.expect("body");
    let minimal_json: serde_json::Value = serde_json::from_slice(&minimal_body).expect("json");
    assert_eq!(minimal_json, serde_json::json!({ "name": "Minimal" }));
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
    assert!(
        without_scope
            .headers()
            .get("service-worker-allowed")
            .is_none()
    );
}
