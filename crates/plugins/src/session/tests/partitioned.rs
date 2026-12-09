//! CHIPS `Partitioned` 全局配置与按站点 `SiteSessionCookieOverride` 覆写行为测试。

use super::support::{body, counter};
use crate::session::{MemorySessionStore, Session, SessionPlugin};
use axum::body::Body;
use axum::extract::Request;
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use kxed_core::testing::PluginHarness;
use kxed_web_site::{SitePolicy, SiteSessionCookieOverride};
use std::sync::Arc;
use tower::ServiceExt;

async fn write_with_extra_cookie(session: Session) -> Response {
    session.insert("seen", true).await.unwrap();
    let mut response = "ok".into_response();
    response
        .headers_mut()
        .append(SET_COOKIE, HeaderValue::from_static("theme=dark; Path=/"));
    response
}

async fn rotate_then_fail(session: Session) -> StatusCode {
    session.cycle_id().await.unwrap();
    session.save().await.unwrap();
    StatusCode::SERVICE_UNAVAILABLE
}

async fn flush_session(session: Session) -> &'static str {
    session.flush().await.unwrap();
    "flushed"
}

fn set_cookies(response: &Response) -> Vec<String> {
    response
        .headers()
        .get_all(SET_COOKIE)
        .iter()
        .map(|value| value.to_str().unwrap().to_owned())
        .collect()
}

fn cookie_pair(header: &str) -> String {
    header.split(';').next().unwrap().to_owned()
}

fn assert_partitioned_iframe(header: &str, name: &str) {
    assert!(
        header.starts_with(&format!("{name}=")),
        "expected cookie name {name}: {header}"
    );
    for attr in ["SameSite=None", "Secure", "Partitioned"] {
        assert!(header.contains(attr), "missing {attr}: {header}");
    }
    assert_eq!(
        header.matches("Partitioned").count(),
        1,
        "duplicate Partitioned attribute: {header}"
    );
}

fn request_with(uri: &str, cookie: Option<&str>, policy: Option<SitePolicy>) -> Request {
    let mut builder = Request::builder().uri(uri);
    if let Some(cookie) = cookie {
        builder = builder.header(COOKIE, cookie);
    }
    let mut request = builder.body(Body::empty()).unwrap();
    if let Some(policy) = policy {
        request.extensions_mut().insert(Arc::new(policy));
    }
    request
}

#[tokio::test]
async fn partitioned_startup_rejects_incompatible_cookie_settings() {
    for (same_site, secure) in [("lax", true), ("none", false)] {
        let error = PluginHarness::new()
            .config_override("session.cookie.partitioned", true)
            .config_override("session.cookie.same_site", same_site)
            .config_override("session.cookie.secure", secure)
            .plugin(SessionPlugin::new())
            .boot()
            .await
            .err()
            .expect("incompatible partitioned settings must fail startup")
            .to_string();
        assert!(error.contains("partitioned"), "{error}");
    }
}

#[tokio::test]
async fn global_partitioned_emits_chips_attribute_across_save_rotation_and_flush() {
    let router = Router::new()
        .route("/count", get(counter))
        .route("/extra", get(write_with_extra_cookie))
        .route("/rotate", get(rotate_then_fail))
        .route("/flush", get(flush_session));
    let mut running = PluginHarness::new()
        .config_override("session.cookie.partitioned", true)
        .config_override("session.cookie.same_site", "none")
        .config_override("session.cookie.secure", true)
        .plugin(SessionPlugin::new())
        .boot_http(router, None)
        .await
        .unwrap();
    let router = running.http().unwrap();

    let first = router
        .clone()
        .oneshot(request_with("/count", None, None))
        .await
        .unwrap();
    let header = set_cookies(&first).pop().unwrap();
    assert_partitioned_iframe(&header, "id");
    let pair = cookie_pair(&header);

    let extra = router
        .clone()
        .oneshot(request_with("/extra", None, None))
        .await
        .unwrap();
    let headers = set_cookies(&extra);
    assert_eq!(headers.len(), 2, "{headers:?}");
    let theme = headers.iter().find(|h| h.starts_with("theme=")).unwrap();
    assert!(!theme.contains("Partitioned"), "{theme}");
    let session_header = headers.iter().find(|h| h.starts_with("id=")).unwrap();
    assert_partitioned_iframe(session_header, "id");

    let rotated = router
        .clone()
        .oneshot(request_with("/rotate", Some(&pair), None))
        .await
        .unwrap();
    assert_eq!(rotated.status(), StatusCode::SERVICE_UNAVAILABLE);
    let rotated_header = set_cookies(&rotated).pop().unwrap();
    assert_partitioned_iframe(&rotated_header, "id");
    let rotated_pair = cookie_pair(&rotated_header);
    assert_ne!(rotated_pair, pair);

    let flushed = router
        .oneshot(request_with("/flush", Some(&rotated_pair), None))
        .await
        .unwrap();
    assert_eq!(flushed.status(), StatusCode::OK);
    let removal = set_cookies(&flushed).pop().unwrap();
    assert!(removal.starts_with("id="), "{removal}");
    assert!(removal.contains("Secure"), "{removal}");
    assert!(removal.contains("Partitioned"), "{removal}");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn site_policy_cookie_override_isolates_name_chips_and_bounds_cache() {
    let router = Router::new().route("/", get(counter));
    let mut running = PluginHarness::new()
        .plugin(SessionPlugin::new())
        .boot_http(router, None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    let iframe_policy = SitePolicy::new()
        .with_session_cookie(SiteSessionCookieOverride::partitioned_iframe().with_name("tg_sid"));

    let first = router
        .clone()
        .oneshot(request_with("/", None, Some(iframe_policy.clone())))
        .await
        .unwrap();
    let header = set_cookies(&first).pop().unwrap();
    assert_eq!(body(first.into_body()).await, "0");
    assert_partitioned_iframe(&header, "tg_sid");
    let tg_cookie = cookie_pair(&header);

    let second = router
        .clone()
        .oneshot(request_with("/", Some(&tg_cookie), Some(iframe_policy)))
        .await
        .unwrap();
    assert_eq!(body(second.into_body()).await, "1");

    let default_response = router
        .clone()
        .oneshot(request_with("/", Some(&tg_cookie), None))
        .await
        .unwrap();
    let default_header = set_cookies(&default_response).pop().unwrap();
    assert_eq!(body(default_response.into_body()).await, "0");
    assert!(default_header.starts_with("id="), "{default_header}");
    assert!(!default_header.contains("Partitioned"), "{default_header}");

    let invalid = SitePolicy::new()
        .with_session_cookie(SiteSessionCookieOverride::new().with_partitioned(true));
    let rejected = router
        .clone()
        .oneshot(request_with("/", None, Some(invalid)))
        .await
        .unwrap();
    assert_eq!(rejected.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(rejected.headers().get(SET_COOKIE).is_none());

    // 超过 64 个不同覆写时回退按次构建，确保不会因缓存上限失败。
    for index in 0..70 {
        let name = format!("s_{index}");
        let policy = SitePolicy::new().with_session_cookie(
            SiteSessionCookieOverride::partitioned_iframe().with_name(name.as_str()),
        );
        let response = router
            .clone()
            .oneshot(request_with("/", None, Some(policy)))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let header = set_cookies(&response).pop().unwrap();
        assert_partitioned_iframe(&header, &name);
    }
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn cookie_override_preserves_key_rotation_reissue_with_partitioned() {
    let store = MemorySessionStore::new(16, 16);
    let key_old = STANDARD.encode(std::array::from_fn::<u8, 64, _>(|i| {
        1_u8.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8)
    }));
    let key_new = STANDARD.encode(std::array::from_fn::<u8, 64, _>(|i| {
        2_u8.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8)
    }));
    let policy = SitePolicy::new()
        .with_session_cookie(SiteSessionCookieOverride::partitioned_iframe().with_name("tg_sid"));

    let mut before = PluginHarness::new()
        .config_override("session.cookie.protection.mode", "signed")
        .config_override("app.key", &key_old)
        .plugin(SessionPlugin::backend(store.clone()))
        .boot_http(Router::new().route("/", get(counter)), None)
        .await
        .unwrap();
    let first = before
        .http()
        .unwrap()
        .oneshot(request_with("/", None, Some(policy.clone())))
        .await
        .unwrap();
    let old_cookie = cookie_pair(&set_cookies(&first).pop().unwrap());
    before.shutdown().await.unwrap();

    let mut rotated = PluginHarness::new()
        .config_override("session.cookie.protection.mode", "signed")
        .config_override("app.key", &key_new)
        .config_override("app.previous_keys", vec![key_old])
        .plugin(SessionPlugin::backend(store))
        .boot_http(Router::new().route("/", get(counter)), None)
        .await
        .unwrap();
    let response = rotated
        .http()
        .unwrap()
        .oneshot(request_with("/", Some(&old_cookie), Some(policy)))
        .await
        .unwrap();
    let reissued_header = set_cookies(&response).pop().unwrap();
    assert_eq!(body(response.into_body()).await, "1");
    assert_partitioned_iframe(&reissued_header, "tg_sid");
    assert_ne!(cookie_pair(&reissued_header), old_cookie);
    rotated.shutdown().await.unwrap();
}
