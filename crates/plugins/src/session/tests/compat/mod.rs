//! 真实 `SessionPlugin` + `kxed_core::crypto::AppKey` + `tower_sessions_core::session::Id` 与纯 `cookie 0.18` 双向互认测试。

mod attributes_and_store;
mod bidirectional;
mod golden_fixture;

use super::support::body;
use crate::session::{Session, SessionPlugin};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use cookie::{Cookie, CookieJar, Key};
use kxed_core::crypto::AppKey;
use kxed_core::http::Body;
use kxed_core::http::Request;
use kxed_core::http::Response;
use kxed_core::http::Router;
use kxed_core::http::get;
use kxed_core::http::header::{COOKIE, SET_COOKIE};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use zeroize::Zeroizing;

pub(super) const DERIVED_PURPOSE: &str = "session cookie";
pub(super) const COOKIE_KEY_BYTES: usize = 64;

pub(super) fn fixed_app_key_b64(seed: u8) -> String {
    let bytes: [u8; 64] =
        std::array::from_fn(|i| seed.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8));
    STANDARD.encode(bytes)
}

pub(super) fn fixed_app_key(seed: u8) -> AppKey {
    AppKey::from_base64(&fixed_app_key_b64(seed)).expect("64-byte test AppKey must be valid")
}

/// 用真实 `kxed_core::crypto::AppKey::derive` 派生纯 `cookie 0.18` `Key`。
pub(super) fn derive_native_cookie_key(app_key: &AppKey) -> Key {
    let mut bytes = Zeroizing::new([0u8; COOKIE_KEY_BYTES]);
    app_key.derive(DERIVED_PURPOSE, bytes.as_mut_slice());
    Key::from(bytes.as_slice())
}

/// 纯 `cookie 0.18`（`CookieJar`）签发 signed / private Cookie，不经 `tower-cookies` 中间件。
pub(super) fn native_issue_cookie(key: &Key, private: bool, name: &str, value: &str) -> String {
    let mut jar = CookieJar::new();
    let cookie = Cookie::build((name.to_owned(), value.to_owned()))
        .http_only(true)
        .secure(true)
        .path("/")
        .build();
    if private {
        jar.private_mut(key).add(cookie);
    } else {
        jar.signed_mut(key).add(cookie);
    }
    jar.delta()
        .next()
        .expect("native cookie jar must emit delta")
        .to_string()
}

/// 纯 `cookie 0.18`（`CookieJar` + `Cookie::parse_encoded`）读取并验签/解密 Cookie。
pub(super) fn native_read_cookie(
    key: &Key,
    private: bool,
    cookie_header: &str,
    name: &str,
) -> Option<String> {
    let mut jar = CookieJar::new();
    for pair in cookie_header.split(';') {
        if let Ok(cookie) = Cookie::parse_encoded(pair.trim().to_owned()) {
            jar.add_original(cookie);
        }
    }
    let opened = if private {
        jar.private(key).get(name)
    } else {
        jar.signed(key).get(name)
    };
    opened.map(|c| c.value().to_owned())
}

pub(super) fn set_cookie_header(response: &Response) -> String {
    response
        .headers()
        .get(SET_COOKIE)
        .expect("response must include Set-Cookie")
        .to_str()
        .expect("Set-Cookie must be valid ASCII")
        .to_owned()
}

pub(super) fn cookie_pair(set_cookie: &str) -> String {
    set_cookie
        .split(';')
        .next()
        .expect("Set-Cookie must start with name=value")
        .trim()
        .to_owned()
}

pub(super) fn parse_set_cookie(set_cookie: &str) -> Cookie<'static> {
    Cookie::parse_encoded(set_cookie.to_owned()).expect("Set-Cookie must parse cleanly")
}

pub(super) fn tamper_cookie_pair(pair: &str) -> String {
    let (name, value) = pair.split_once('=').expect("cookie pair must contain '='");
    let mut bytes = value.as_bytes().to_vec();
    let idx = bytes.len() / 2;
    bytes[idx] = if bytes[idx] == b'A' { b'B' } else { b'A' };
    format!("{name}={}", String::from_utf8(bytes).unwrap())
}

pub(super) fn request_to(uri: &str, cookie: Option<&str>) -> Request {
    let mut builder = Request::builder().uri(uri);
    if let Some(cookie) = cookie {
        builder = builder.header(COOKIE, cookie);
    }
    builder.body(Body::empty()).unwrap()
}

pub(super) async fn set_profile(session: Session) -> String {
    let next = session.get::<u64>("counter").await.unwrap().unwrap_or(0) + 1;
    session.insert("counter", next).await.unwrap();
    session.insert("user", "alice").await.unwrap();
    session.save().await.unwrap();
    let id = session.id().map(|id| id.to_string()).unwrap_or_default();
    format!("{next}|{id}")
}

pub(super) async fn read_profile(session: Session) -> String {
    let counter = session.get::<u64>("counter").await.unwrap().unwrap_or(0);
    let user = session
        .get::<String>("user")
        .await
        .unwrap()
        .unwrap_or_default();
    let id = session.id().map(|id| id.to_string()).unwrap_or_default();
    format!("{counter}|{user}|{id}")
}

pub(super) async fn flush_session(session: Session) -> &'static str {
    session.flush().await.unwrap();
    "flushed"
}

pub(super) fn compat_router() -> Router {
    Router::new()
        .route("/set", get(set_profile))
        .route("/get", get(read_profile))
        .route("/flush", get(flush_session))
}

pub(super) async fn boot_stateless(seed: u8, previous_seeds: &[u8]) -> RunningPluginHarness {
    let previous: Vec<String> = previous_seeds
        .iter()
        .map(|s| fixed_app_key_b64(*s))
        .collect();
    PluginHarness::new()
        .config_override("session.backend", "cookie")
        .config_override("app.key", fixed_app_key_b64(seed))
        .config_override("app.previous_keys", previous)
        .plugin(SessionPlugin::new())
        .boot_http(compat_router(), None)
        .await
        .unwrap()
}

pub(super) async fn read_body(response: Response) -> String {
    body(response.into_body()).await
}
