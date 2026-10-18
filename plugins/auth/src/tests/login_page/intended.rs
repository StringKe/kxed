//! 不用 Fly 的 session 站点的完整往返：认证层 302 到带 `return_to` 的登录页，登录页 GET 存下它，登录清空匿名数据时保留它，
//! 登录 POST 之后取出一次；站外与被浏览器改写成站外的地址不存，也不留下上一次的值。

use super::{accepting, call, routes, store, BROWSER};
use crate::{
    remember_intended, take_intended, AuthPlugin, AuthPrincipal, AuthSessions, LoginOptions,
};
use axum::http::{Method, StatusCode};
use kxed_core::testing::PluginHarness;
use kxed_plugin_session::{MemorySessionStore, Session, SessionPlugin, SessionRecords};
use percent_encoding::percent_decode_str;
use std::sync::Arc;

fn decoded(raw: &str) -> String {
    percent_decode_str(raw).decode_utf8_lossy().into_owned()
}

#[tokio::test]
async fn the_return_to_of_a_guest_redirect_survives_the_login_and_is_taken_once() {
    let cookies = MemorySessionStore::new(16, 16);
    let auth = AuthPlugin::new()
        .with_store(store(), accepting())
        .with_sessions()
        .with_login_page("/sign-in");
    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "required")
        .plugin(SessionPlugin::backend(cookies.clone()))
        .plugin(auth)
        .boot_http(routes(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    let (status, location) = call(
        &router,
        Method::GET,
        "/orders?tab=open",
        Some(BROWSER),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FOUND);
    let location = location.expect("the guest redirect has a Location");
    let raw = location
        .strip_prefix("/sign-in?return_to=")
        .unwrap_or_else(|| panic!("{location}"));

    let session = Session::new(None, Arc::new(SessionRecords::new(cookies)), None);
    session.insert("anonymous", "draft").await.unwrap();
    assert!(remember_intended(&session, &decoded(raw)).await.unwrap());
    let sessions = running.state::<AuthSessions>().unwrap();
    sessions
        .login(
            &session,
            AuthPrincipal::new("alice"),
            LoginOptions::default(),
        )
        .await
        .unwrap();
    assert_eq!(session.get::<String>("anonymous").await.unwrap(), None);
    assert_eq!(
        take_intended(&session).await.unwrap().as_deref(),
        Some("/orders?tab=open")
    );
    assert_eq!(take_intended(&session).await.unwrap(), None, "used once");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn hostile_return_addresses_are_not_remembered_and_clear_the_previous_one() {
    let cookies = MemorySessionStore::new(16, 16);
    let session = Session::new(None, Arc::new(SessionRecords::new(cookies)), None);
    for hostile in kxed_core::testing::HOSTILE_RETURN_PATHS {
        assert!(remember_intended(&session, "/orders").await.unwrap());
        assert!(
            !remember_intended(&session, &decoded(hostile))
                .await
                .unwrap(),
            "{hostile}"
        );
        assert_eq!(take_intended(&session).await.unwrap(), None, "{hostile}");
    }
}
