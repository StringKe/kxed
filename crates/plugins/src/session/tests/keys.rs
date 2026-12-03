//! 会话 Cookie 保护密钥默认从 `app.key` 派生，轮换前密钥签发的 Cookie 在同一响应内重签为新密钥且不中断登录态。

use super::support::{body, counter_with_id, request};
use crate::session::{persist_until, MemorySessionStore, Session, SessionPlugin};
use axum::http::header::SET_COOKIE;
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::ConfigLoader;
use time::OffsetDateTime;
use tower::ServiceExt;

fn app_key(byte: u8) -> String {
    let bytes: [u8; 64] =
        std::array::from_fn(|i| byte.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8));
    STANDARD.encode(bytes)
}

/// 前后两次启动共用一个 store，模拟滚动重启后同一份 session 记录仍在。
async fn derived(
    store: &MemorySessionStore,
    mode: &str,
    key: u8,
    previous: &[u8],
) -> RunningPluginHarness {
    let previous: Vec<String> = previous.iter().map(|byte| app_key(*byte)).collect();
    PluginHarness::new()
        .config_override("session.cookie.protection.mode", mode)
        .config_override("app.key", app_key(key))
        .config_override("app.previous_keys", previous)
        .plugin(SessionPlugin::backend(store.clone()))
        .boot_http(Router::new().route("/", get(counter_with_id)), None)
        .await
        .unwrap()
}

fn set_cookie(response: &Response) -> Option<String> {
    let header = response.headers().get(SET_COOKIE)?.to_str().ok()?;
    Some(header.split(';').next()?.to_owned())
}

async fn issue(running: &mut RunningPluginHarness) -> String {
    let response = running
        .http()
        .unwrap()
        .oneshot(request(None))
        .await
        .unwrap();
    set_cookie(&response).expect("a new session sets a cookie")
}

#[tokio::test]
async fn rotating_app_key_reissues_old_cookies_without_losing_the_session() {
    for mode in ["signed", "private"] {
        let store = MemorySessionStore::new(16, 16);
        let mut before = derived(&store, mode, 1, &[]).await;
        let old = issue(&mut before).await;
        before.shutdown().await.unwrap();

        let mut rotated = derived(&store, mode, 2, &[1]).await;
        let router = rotated.http().unwrap();
        let response = router.clone().oneshot(request(Some(&old))).await.unwrap();
        let fresh = set_cookie(&response).expect("the old cookie is reissued");
        assert_ne!(fresh, old, "{mode}");
        assert!(body(response.into_body()).await.starts_with("1|"), "{mode}");
        let response = router.oneshot(request(Some(&fresh))).await.unwrap();
        assert!(body(response.into_body()).await.starts_with("2|"), "{mode}");
        rotated.shutdown().await.unwrap();

        let mut dropped = derived(&store, mode, 2, &[]).await;
        let response = dropped
            .http()
            .unwrap()
            .oneshot(request(Some(&old)))
            .await
            .unwrap();
        assert!(
            body(response.into_body()).await.starts_with("0|"),
            "{mode}: a cookie of a removed key no longer restores the session"
        );
        dropped.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn explicit_keys_override_app_key_and_keep_their_own_previous_keys() {
    let store = MemorySessionStore::new(16, 16);
    let explicit = |key: u8, previous: Vec<String>| {
        PluginHarness::new()
            .config_override("session.cookie.protection.mode", "signed")
            .config_override("session.cookie.protection.key", app_key(key))
            .config_override("session.cookie.protection.previous_keys", previous)
            .config_override("app.key", app_key(9))
            .plugin(SessionPlugin::backend(store.clone()))
            .boot_http(Router::new().route("/", get(counter_with_id)), None)
    };
    let mut before = explicit(3, Vec::new()).await.unwrap();
    let old = issue(&mut before).await;
    before.shutdown().await.unwrap();
    let mut rotated = explicit(4, vec![app_key(3)]).await.unwrap();
    let response = rotated
        .http()
        .unwrap()
        .oneshot(request(Some(&old)))
        .await
        .unwrap();
    assert!(set_cookie(&response).is_some_and(|fresh| fresh != old));
    assert!(body(response.into_body()).await.starts_with("1|"));
    rotated.shutdown().await.unwrap();
}

/// 预检只有类型声明时跑 `check_type_config`：缺 key 时类型预检、实例预检与启动给出同一条错误。
#[tokio::test]
async fn a_protected_cookie_without_any_key_fails_the_check_and_start_alike() {
    let probe = ProcessLocalProbe::new(
        ConfigLoader::testing()
            .with_override("session.cookie.protection.mode", "private")
            .unwrap()
            .load()
            .unwrap(),
        Vec::new(),
    );
    let checked = <SessionPlugin as Plugin>::check_type_config(&probe)
        .expect_err("no key must fail the type check")
        .to_string();
    assert!(checked.contains("app.key"), "{checked}");
    let instance = SessionPlugin::new()
        .check_config(&probe)
        .expect_err("no key must fail the instance check");
    assert_eq!(instance.to_string(), checked);
    let error = PluginHarness::new()
        .config_override("session.cookie.protection.mode", "private")
        .plugin(SessionPlugin::new())
        .boot()
        .await
        .err()
        .expect("no key must fail the start");
    assert!(error.is_configuration(), "{error}");
    assert!(error.to_string().contains(&checked), "{error}\n{checked}");
    let orphan = ConfigLoader::testing()
        .with_override("session.cookie.protection.mode", "signed")
        .unwrap()
        .with_override("session.cookie.protection.previous_keys", vec![app_key(3)])
        .unwrap()
        .load()
        .unwrap()
        .config::<crate::session::SessionConfig>()
        .err()
        .expect("previous keys without an explicit key are rejected")
        .to_string();
    assert!(!orphan.contains(&app_key(3)), "{orphan}");
}

async fn remember(session: Session) -> &'static str {
    let until = OffsetDateTime::now_utc() + time::Duration::days(30);
    persist_until(&session, until).await.unwrap();
    "remembered"
}

async fn touch(session: Session) -> &'static str {
    session.insert("seen", true).await.unwrap();
    "touched"
}

fn max_age(cookie_header: &str) -> i64 {
    cookie_header
        .split(';')
        .find_map(|part| part.trim().strip_prefix("Max-Age="))
        .expect("a persistent cookie has Max-Age")
        .parse()
        .unwrap()
}

async fn peek(session: Session) -> &'static str {
    let _ = session.get_value("seen").await.unwrap();
    "peeked"
}

/// 持久期限保存在会话记录内，后续修改写回或开启 `always_save` 的请求继续下发长周期 `Max-Age`，不会被默认 `session.expiry` 缩短。
#[tokio::test]
async fn a_persistent_session_keeps_its_lifetime_on_later_saves() {
    keeps_persistent_lifetime(|| PluginHarness::new().plugin(SessionPlugin::new())).await;
}

/// `harness` 给出已注册 session 的 harness，各存储后端共用这一组断言。
pub(super) async fn keeps_persistent_lifetime(harness: impl Fn() -> PluginHarness) {
    for always_save in [false, true] {
        let mut running = harness()
            .config_override("session.always_save", always_save)
            .boot_http(
                Router::new()
                    .route("/remember", get(remember))
                    .route("/touch", get(touch))
                    .route("/peek", get(peek)),
                None,
            )
            .await
            .unwrap();
        let router = running.http().unwrap();
        let request = |uri: &str, cookie: Option<&str>| {
            let mut builder = axum::http::Request::builder().uri(uri);
            if let Some(cookie) = cookie {
                builder = builder.header(axum::http::header::COOKIE, cookie);
            }
            builder.body(axum::body::Body::empty()).unwrap()
        };
        let response = router
            .clone()
            .oneshot(request("/remember", None))
            .await
            .unwrap();
        let header = response.headers()[SET_COOKIE].to_str().unwrap().to_owned();
        let day = 86_400;
        assert!(max_age(&header) > 29 * day, "{header}");
        let cookie = header.split(';').next().unwrap().to_owned();
        let later = if always_save { "/peek" } else { "/touch" };
        let response = router.oneshot(request(later, Some(&cookie))).await.unwrap();
        let header = response.headers()[SET_COOKIE].to_str().unwrap();
        assert!(max_age(header) > 29 * day, "{later}: {header}");
        running.shutdown().await.unwrap();
    }
}
