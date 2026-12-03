use super::support::{body, counter_with_id, request};
use crate::session::cookie_keys::CookieSessionKeys;
use crate::session::store::cookie::cipher::{CookiePayload, CookieSessionCipher};
use crate::session::SessionPlugin;
use axum::http::header::SET_COOKIE;
use axum::routing::get;
use axum::Router;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use kxed_core::crypto::AppKey;
use kxed_core::testing::PluginHarness;
use std::collections::HashMap;
use time::OffsetDateTime;
use tower::ServiceExt;
use tower_sessions::session::Id;

fn key_b64(byte: u8) -> String {
    let bytes: [u8; 64] =
        std::array::from_fn(|i| byte.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8));
    STANDARD.encode(bytes)
}

fn cookie_pair(response: &axum::response::Response) -> Option<String> {
    let header = response.headers().get(SET_COOKIE)?.to_str().ok()?;
    Some(header.split(';').next()?.to_owned())
}

#[tokio::test]
async fn cookie_backend_rejects_tampering_wrong_cookie_name_and_expired_replay() {
    let mut running = PluginHarness::new()
        .config_override("session.backend", "cookie")
        .config_override("app.key", key_b64(11))
        .plugin(SessionPlugin::new())
        .boot_http(Router::new().route("/", get(counter_with_id)), None)
        .await
        .unwrap();
    let http = running.http().unwrap();

    let res = http.clone().oneshot(request(None)).await.unwrap();
    let valid = cookie_pair(&res).unwrap();

    // 篡改密文被拒
    let (name, value) = valid.split_once('=').unwrap();
    let mut bytes = value.as_bytes().to_vec();
    bytes[0] = if bytes[0] == b'A' { b'B' } else { b'A' };
    let tampered = format!("{name}={}", String::from_utf8(bytes).unwrap());
    let res = http
        .clone()
        .oneshot(request(Some(&tampered)))
        .await
        .unwrap();
    assert!(body(res.into_body()).await.starts_with("0|"));

    // 换 Cookie 名（AAD 绑定）解封失败
    let key = AppKey::from_bytes(&[11_u8; 64]).unwrap();
    let cipher = CookieSessionCipher::new(CookieSessionKeys {
        current: key,
        previous: Vec::new(),
    });
    let now = OffsetDateTime::now_utc().unix_timestamp();
    let mut data = HashMap::new();
    data.insert("counter".to_owned(), serde_json::json!(99));
    let other_name_token = cipher
        .seal(
            "other_cookie",
            &CookiePayload::new(Id::default(), now + 3600, now, data.clone()),
            2048,
        )
        .unwrap();
    let res = http
        .clone()
        .oneshot(request(Some(&format!("id={other_name_token}"))))
        .await
        .unwrap();
    assert!(body(res.into_body()).await.starts_with("0|"));

    // 过期重放被拒
    let expired_token = cipher
        .seal(
            "id",
            &CookiePayload::new(Id::default(), now - 10, now - 100, data),
            2048,
        )
        .unwrap();
    let res = http
        .oneshot(request(Some(&format!("id={expired_token}"))))
        .await
        .unwrap();
    assert!(body(res.into_body()).await.starts_with("0|"));
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn cookie_backend_supports_explicit_protection_key_rotation() {
    let mut before = PluginHarness::new()
        .config_override("session.backend", "cookie")
        .config_override("session.cookie.protection.mode", "private")
        .config_override("session.cookie.protection.key", key_b64(21))
        .plugin(SessionPlugin::new())
        .boot_http(Router::new().route("/", get(counter_with_id)), None)
        .await
        .unwrap();
    let res = before.http().unwrap().oneshot(request(None)).await.unwrap();
    let old = cookie_pair(&res).unwrap();
    before.shutdown().await.unwrap();

    let mut rotated = PluginHarness::new()
        .config_override("session.backend", "cookie")
        .config_override("session.cookie.protection.mode", "private")
        .config_override("session.cookie.protection.key", key_b64(22))
        .config_override("session.cookie.protection.previous_keys", vec![key_b64(21)])
        .plugin(SessionPlugin::new())
        .boot_http(Router::new().route("/", get(counter_with_id)), None)
        .await
        .unwrap();
    let res = rotated
        .http()
        .unwrap()
        .oneshot(request(Some(&old)))
        .await
        .unwrap();
    let fresh = cookie_pair(&res).expect("re-encrypted cookie must be issued");
    assert_ne!(fresh, old);
    assert!(body(res.into_body()).await.starts_with("1|"));
    rotated.shutdown().await.unwrap();
}
