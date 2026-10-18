//! 不用 Fly 的 session 站点的完整往返：认证层 302 到带 `return_to` 的登录页，登录页 GET 存下它，登录清空匿名数据时保留它，
//! 登录 POST 之后取出一次；站外地址、账户路由与另一个 guard 存下的地址都取不到，也不留下上一次的值。

use super::{accepting, call, routes, store, BROWSER};
use crate::{AuthGuard, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessions, LoginOptions};
use axum::http::{Method, StatusCode};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_plugin_session::{MemorySessionStore, Session, SessionPlugin, SessionRecords};
use percent_encoding::percent_decode_str;
use std::sync::Arc;

const ACCOUNT_ROUTES: &[&str] = &["/sign-in", "/sign-out"];

fn decoded(raw: &str) -> String {
    percent_decode_str(raw).decode_utf8_lossy().into_owned()
}

/// 缺省 guard `user` 的登录页是 `/sign-in`，`admin` guard 另有自己的 cookie 登录。
async fn boot(cookies: &MemorySessionStore) -> RunningPluginHarness {
    let admin = AuthGuard::new("admin")
        .unwrap()
        .with_store(store(), accepting())
        .with_sessions();
    let auth = AuthPlugin::new()
        .with_store(store(), accepting())
        .with_sessions()
        .with_login_page("/sign-in")
        .guard(admin);
    PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "required")
        .plugin(SessionPlugin::backend(cookies.clone()))
        .plugin(auth)
        .boot_http(routes(), None)
        .await
        .unwrap()
}

fn guard(running: &RunningPluginHarness, name: &str) -> Arc<AuthSessions> {
    let guards = running.require_state::<AuthGuards>().unwrap();
    guards.get(name).unwrap().clone()
}

fn session(cookies: &MemorySessionStore) -> Session {
    Session::new(None, Arc::new(SessionRecords::new(cookies.clone())), None)
}

#[tokio::test]
async fn the_return_to_of_a_guest_redirect_survives_the_login_and_is_taken_once() {
    let cookies = MemorySessionStore::new(16, 16);
    let mut running = boot(&cookies).await;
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

    let session = session(&cookies);
    session.insert("anonymous", "draft").await.unwrap();
    let user = guard(&running, "user");
    let return_to = decoded(raw);
    let remembered = user.remember_intended(&session, Some(return_to.as_str()), ACCOUNT_ROUTES);
    assert!(remembered.await.unwrap());
    user.login(
        &session,
        AuthPrincipal::new("alice"),
        LoginOptions::default(),
    )
    .await
    .unwrap();
    assert_eq!(session.get::<String>("anonymous").await.unwrap(), None);
    let taken = user.take_intended(&session, ACCOUNT_ROUTES).await.unwrap();
    assert_eq!(taken.as_deref(), Some("/orders?tab=open"));
    let again = user.take_intended(&session, ACCOUNT_ROUTES).await.unwrap();
    assert_eq!(again, None, "used once");
    running.shutdown().await.unwrap();
}

/// 站外地址、账户路由本身与段边界下的子路径都不存，同时删掉上一次留下的值；不带 `return_to` 再打开登录页也一样。
#[tokio::test]
async fn rejected_or_missing_return_addresses_clear_the_previous_one() {
    let cookies = MemorySessionStore::new(16, 16);
    let mut running = boot(&cookies).await;
    let user = guard(&running, "user");
    let session = session(&cookies);
    let hostile = kxed_core::testing::HOSTILE_RETURN_PATHS
        .iter()
        .map(|raw| Some(decoded(raw)));
    let accounts = ["/sign-in", "/sign-in?next=/", "/sign-out", "/sign-out/now"];
    let rejected = hostile
        .chain(accounts.map(|path| Some(path.to_owned())))
        .chain([None]);
    for return_to in rejected {
        let previous = user.remember_intended(&session, Some("/orders"), ACCOUNT_ROUTES);
        assert!(previous.await.unwrap());
        let remembered = user.remember_intended(&session, return_to.as_deref(), ACCOUNT_ROUTES);
        assert!(!remembered.await.unwrap(), "{return_to:?}");
        let taken = user.take_intended(&session, ACCOUNT_ROUTES).await.unwrap();
        assert_eq!(taken, None, "{return_to:?}");
    }
    running.shutdown().await.unwrap();
}

/// 原地址按 guard 存：一个 guard 的登录页存下的地址，另一个 guard 登录后取不到，也不会被它删掉。
#[tokio::test]
async fn another_guard_does_not_take_the_intended_address() {
    let cookies = MemorySessionStore::new(16, 16);
    let mut running = boot(&cookies).await;
    let (user, admin) = (guard(&running, "user"), guard(&running, "admin"));
    let session = session(&cookies);
    let remembered = user.remember_intended(&session, Some("/orders"), ACCOUNT_ROUTES);
    assert!(remembered.await.unwrap());
    let taken = admin.take_intended(&session, ACCOUNT_ROUTES).await.unwrap();
    assert_eq!(taken, None);
    let taken = user.take_intended(&session, ACCOUNT_ROUTES).await.unwrap();
    assert_eq!(taken.as_deref(), Some("/orders"));
    running.shutdown().await.unwrap();
}

/// 取出时按写入的同一规则再校验：绕过 `remember_intended` 写进 session 的账户路由与站外地址取不到。
#[tokio::test]
async fn a_stored_address_is_checked_again_when_taken() {
    let cookies = MemorySessionStore::new(16, 16);
    let mut running = boot(&cookies).await;
    let user = guard(&running, "user");
    let session = session(&cookies);
    let key = crate::intended::intended_key(user.guard());
    for stored in ["/sign-out", "//evil.example", "/\\evil.example"] {
        session.insert(&key, stored).await.unwrap();
        let taken = user.take_intended(&session, ACCOUNT_ROUTES).await.unwrap();
        assert_eq!(taken, None, "{stored}");
        assert_eq!(session.get::<String>(&key).await.unwrap(), None, "{stored}");
    }
    running.shutdown().await.unwrap();
}
