use super::support::{body, counter_with_id, request};
use crate::session::SessionPlugin;
use axum::http::header::SET_COOKIE;
use axum::routing::get;
use axum::Router;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use tower::ServiceExt;

fn key() -> String {
    let bytes: [u8; 64] =
        std::array::from_fn(|i| 7_u8.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8));
    STANDARD.encode(bytes)
}

async fn protected(mode: &str) -> RunningPluginHarness {
    PluginHarness::new()
        .config_override("session.cookie.protection.mode", mode)
        .config_override("session.cookie.protection.key", key())
        .plugin(SessionPlugin::new())
        .boot_http(Router::new().route("/", get(counter_with_id)), None)
        .await
        .unwrap()
}

async fn issue(running: &mut RunningPluginHarness) -> (String, String) {
    let response = running
        .http()
        .unwrap()
        .oneshot(request(None))
        .await
        .unwrap();
    let cookie = response
        .headers()
        .get(SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let value = cookie.split_once('=').unwrap().1.to_owned();
    (cookie, value)
}

fn tampered(cookie: &str) -> String {
    let (name, value) = cookie.split_once('=').unwrap();
    let mut bytes = value.as_bytes().to_vec();
    bytes[0] = if bytes[0] == b'A' { b'B' } else { b'A' };
    format!("{name}={}", String::from_utf8(bytes).unwrap())
}

#[tokio::test]
async fn signed_cookies_round_trip_and_reject_tampering() {
    let mut running = protected("signed").await;
    let (cookie, value) = issue(&mut running).await;

    let router = running.http().unwrap();
    let response = router
        .clone()
        .oneshot(request(Some(&cookie)))
        .await
        .unwrap();
    let restored = body(response.into_body()).await;
    let (count, id) = restored.split_once('|').unwrap();
    assert_eq!(count, "1");
    assert_ne!(value, id, "signed cookies must carry a signature");
    assert!(
        value.ends_with(id),
        "signed cookies keep the plain id: {value}"
    );

    let response = router
        .oneshot(request(Some(&tampered(&cookie))))
        .await
        .unwrap();
    assert!(
        body(response.into_body()).await.starts_with("0|"),
        "a tampered signature must not restore the session"
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn private_cookies_are_opaque_and_still_round_trip() {
    let mut running = protected("private").await;
    let (cookie, value) = issue(&mut running).await;

    let router = running.http().unwrap();
    let response = router
        .clone()
        .oneshot(request(Some(&cookie)))
        .await
        .unwrap();
    let restored = body(response.into_body()).await;
    let (count, id) = restored.split_once('|').unwrap();
    assert_eq!(count, "1");
    assert!(
        !value.contains(id),
        "private cookies must not expose the session id"
    );

    let response = router.oneshot(request(Some(&cookie))).await.unwrap();
    assert!(
        body(response.into_body()).await.starts_with("2|"),
        "private cookies must keep restoring the same session"
    );
    running.shutdown().await.unwrap();
}
