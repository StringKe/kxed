use super::support::{body, counter_with_id, request};
use crate::session::SessionPlugin;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use kxed_core::http::header::{COOKIE, SET_COOKIE};
use kxed_core::http::{Body, HeaderValue, Request, Router, get};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};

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

async fn cookie_backend_harness() -> RunningPluginHarness {
    PluginHarness::new()
        .config_override("session.backend", "cookie")
        .config_override("app.key", key())
        .plugin(SessionPlugin::new())
        .boot_http(Router::new().route("/", get(counter_with_id)), None)
        .await
        .unwrap()
}

async fn issue(running: &mut RunningPluginHarness) -> (String, String) {
    let response = running.http().unwrap().call_oneshot(request(None)).await;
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
    let response = router.call_oneshot(request(Some(&cookie))).await;
    let restored = body(response.into_body()).await;
    let (count, id) = restored.split_once('|').unwrap();
    assert_eq!(count, "1");
    assert_ne!(value, id, "signed cookies must carry a signature");
    assert!(
        value.ends_with(id),
        "signed cookies keep the plain id: {value}"
    );

    let response = router.call_oneshot(request(Some(&tampered(&cookie)))).await;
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
    let response = router.call_oneshot(request(Some(&cookie))).await;
    let restored = body(response.into_body()).await;
    let (count, id) = restored.split_once('|').unwrap();
    assert_eq!(count, "1");
    assert!(
        !value.contains(id),
        "private cookies must not expose the session id"
    );

    let response = router.call_oneshot(request(Some(&cookie))).await;
    assert!(
        body(response.into_body()).await.starts_with("2|"),
        "private cookies must keep restoring the same session"
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn non_ascii_sibling_cookie_does_not_drop_session() {
    let mut running = protected("signed").await;
    let (cookie, _) = issue(&mut running).await;
    let router = running.http().unwrap();

    let utf8_header = HeaderValue::from_bytes(format!("theme=深色; {cookie}").as_bytes()).unwrap();
    let req = Request::builder()
        .uri("/")
        .header(COOKIE, utf8_header)
        .body(Body::empty())
        .unwrap();
    let response = router.call_oneshot(req).await;
    let restored = body(response.into_body()).await;
    assert!(
        restored.starts_with("1|"),
        "UTF-8 sibling cookie must not discard session cookie: {restored}"
    );

    let mut invalid_utf8 = b"legacy=\xff; ".to_vec();
    invalid_utf8.extend_from_slice(cookie.as_bytes());
    let req = Request::builder()
        .uri("/")
        .header(COOKIE, HeaderValue::from_bytes(&invalid_utf8).unwrap())
        .body(Body::empty())
        .unwrap();
    let response = router.call_oneshot(req).await;
    let restored = body(response.into_body()).await;
    assert!(
        restored.starts_with("2|"),
        "non-UTF-8 sibling cookie must not discard session cookie: {restored}"
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn duplicate_session_cookie_takes_last_in_stateful_backend_without_fallback() {
    let mut running = protected("signed").await;
    let (earlier_cookie, _) = issue(&mut running).await;
    let (later_cookie, _) = issue(&mut running).await;
    let router = running.http().unwrap();

    // 记录后者会话 id 并推进计数到 1。
    let later_first = router.call_oneshot(request(Some(&later_cookie))).await;
    let later_body = body(later_first.into_body()).await;
    let (later_count, later_id) = later_body.split_once('|').unwrap();
    assert_eq!(later_count, "1");

    // 存库后端在出现同名 Cookie 时采用最后一个匹配项。
    let combined = format!("{earlier_cookie}; {later_cookie}");
    let response = router.call_oneshot(request(Some(&combined))).await;
    let restored = body(response.into_body()).await;
    assert_eq!(
        restored,
        format!("2|{later_id}"),
        "stateful backend duplicate session cookie must select the last matching cookie"
    );

    // 最后一个同名 Cookie 验签失败时不得回退采用前面的合法会话。
    let invalid_last = format!("{earlier_cookie}; {}", tampered(&later_cookie));
    let response = router.call_oneshot(request(Some(&invalid_last))).await;
    let restored = body(response.into_body()).await;
    assert!(
        restored.starts_with("0|"),
        "invalid last duplicate cookie must not fall back to earlier cookie: {restored}"
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn cookie_backend_duplicate_session_cookie_takes_first() {
    let mut running = cookie_backend_harness().await;
    let (first_cookie, _) = issue(&mut running).await;
    let (second_cookie, _) = issue(&mut running).await;
    let router = running.http().unwrap();

    let first_seen = router.call_oneshot(request(Some(&first_cookie))).await;
    let first_updated = first_seen
        .headers()
        .get(SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let first_body = body(first_seen.into_body()).await;
    let (first_count, first_id) = first_body.split_once('|').unwrap();
    assert_eq!(first_count, "1");

    // cookie 后端同名 Cookie 必须取第一个，不让后排父域同名 Cookie 覆盖首个会话。
    let combined = format!("{first_updated}; {second_cookie}");
    let response = router.call_oneshot(request(Some(&combined))).await;
    let restored = body(response.into_body()).await;
    assert_eq!(
        restored,
        format!("2|{first_id}"),
        "cookie backend duplicate session cookie must select the first matching cookie"
    );

    // 第一个同名 Cookie 被篡改时直接解封失败，不得回退采用后面的同名 Cookie。
    let tampered_first = format!("{}; {second_cookie}", tampered(&first_updated));
    let response = router.call_oneshot(request(Some(&tampered_first))).await;
    let restored = body(response.into_body()).await;
    assert!(
        restored.starts_with("0|"),
        "tampered first duplicate cookie must not fall back to later cookie: {restored}"
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn cookie_backend_non_ascii_sibling_cookie_does_not_drop_session() {
    let mut running = cookie_backend_harness().await;
    let (cookie, _) = issue(&mut running).await;
    let router = running.http().unwrap();

    let utf8_header = HeaderValue::from_bytes(format!("theme=深色; {cookie}").as_bytes()).unwrap();
    let req = Request::builder()
        .uri("/")
        .header(COOKIE, utf8_header)
        .body(Body::empty())
        .unwrap();
    let response = router.call_oneshot(req).await;
    let updated_cookie = response
        .headers()
        .get(SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let restored = body(response.into_body()).await;
    assert!(
        restored.starts_with("1|"),
        "UTF-8 sibling cookie must not discard cookie-backend session: {restored}"
    );

    let mut invalid_utf8 = b"legacy=\xff; ".to_vec();
    invalid_utf8.extend_from_slice(updated_cookie.as_bytes());
    let req = Request::builder()
        .uri("/")
        .header(COOKIE, HeaderValue::from_bytes(&invalid_utf8).unwrap())
        .body(Body::empty())
        .unwrap();
    let response = router.call_oneshot(req).await;
    let restored = body(response.into_body()).await;
    assert!(
        restored.starts_with("2|"),
        "non-UTF-8 sibling cookie must not discard cookie-backend session: {restored}"
    );
    running.shutdown().await.unwrap();
}
