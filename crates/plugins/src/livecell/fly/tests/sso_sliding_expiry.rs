//! 无状态 SSO 滑动续期（半程节流、绝对上限、吊销即失效）与 Hub 登录页重定向死循环回归测试。

use super::service::Directory;
use super::support::Browser;
use crate::auth::{AuthPlugin, MemoryAuthStore};
use crate::livecell::fly::sso_stateless::sliding::{
    DEFAULT_STATELESS_IDLE_TTL_SECS, DEFAULT_STATELESS_MAX_LIFETIME_SECS,
};
use crate::livecell::fly::sso_stateless::{StatelessSsoClaims, StatelessSsoRuntime, now_unix};
use crate::livecell::{FlyAccountPlugin, FlyAccounts, FlySsoConfig, LivecellPlugin};
use crate::session::SessionPlugin;
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use base64::Engine;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{ExposeSecret, GuardName, SecretString};
use kxed_livecell::fly::Panel;
use kxed_livecell::{LiveComponent, RenderCtx, RenderSsr};
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;
use tower::ServiceExt;

const SSO_COOKIE: &str = "kxed_sso";
const SESSION_COOKIE: &str = "hub_session";
const DAY: i64 = 86_400;

struct ProtectedHome;
impl LiveComponent for ProtectedHome {
    fn render(&self, _: RenderCtx<'_>) -> impl RenderSsr {
        "protected-home-body"
    }
}

pub(super) fn shared_key() -> SecretString {
    let raw_key: Vec<u8> = (0u8..64u8)
        .map(|i| i.wrapping_mul(37).wrapping_add(13))
        .collect();
    SecretString::from(base64::engine::general_purpose::STANDARD.encode(raw_key))
}

fn extract_set_cookie_value(headers: &axum::http::HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find_map(|raw| {
            let pair = raw.split(';').next()?.trim();
            let (k, v) = pair.split_once('=')?;
            (k.trim() == name).then(|| v.trim().to_owned())
        })
}

#[test]
fn stateless_sso_defaults_to_7d_idle_30d_max_and_validates_bounds() {
    let default_sso = FlySsoConfig::enabled()
        .with_stateless(true)
        .with_shared_key(shared_key());
    let (idle, max) = default_sso.effective_stateless_window();
    assert_eq!(idle.as_secs(), DEFAULT_STATELESS_IDLE_TTL_SECS);
    assert_eq!(max.as_secs(), DEFAULT_STATELESS_MAX_LIFETIME_SECS);
    assert_eq!(idle.as_secs(), 7 * 86_400);
    assert_eq!(max.as_secs(), 30 * 86_400);
    assert!(default_sso.validate().is_ok());

    let bad_zero = FlySsoConfig::enabled()
        .with_stateless(true)
        .with_shared_key(shared_key())
        .with_stateless_idle_ttl(Duration::ZERO);
    assert!(bad_zero.validate().is_err());

    let bad_order = FlySsoConfig::enabled()
        .with_stateless(true)
        .with_shared_key(shared_key())
        .with_stateless_idle_ttl(Duration::from_secs(10 * 86_400))
        .with_stateless_max_lifetime(Duration::from_secs(7 * 86_400));
    assert!(bad_order.validate().is_err());
}

#[test]
fn sliding_renewal_only_triggers_at_half_ttl_respects_abs_exp_and_preserves_issued_at() {
    let sso = FlySsoConfig::enabled()
        .with_stateless(true)
        .with_cookie_name(SSO_COOKIE)
        .with_shared_key(shared_key())
        .with_stateless_idle_ttl(Duration::from_secs(7 * 86_400))
        .with_stateless_max_lifetime(Duration::from_secs(30 * 86_400));
    let rt = StatelessSsoRuntime::from_config(
        &sso,
        GuardName::new("user").unwrap(),
        false,
        Duration::from_secs(86_400),
    )
    .expect("runtime");

    let login_at = 1_800_000_000_i64;
    let abs_exp = login_at + 30 * DAY;
    let mut claims =
        StatelessSsoClaims::new("alice", login_at, login_at + 7 * DAY).with_abs_exp(abs_exp);

    // 第 1 天：剩余 6 天 > 3.5 天，不续期
    assert!(rt.renewal_claims(&claims, login_at + DAY).is_none());
    // 第 3 天：剩余 4 天 > 3.5 天，不续期
    assert!(rt.renewal_claims(&claims, login_at + 3 * DAY).is_none());

    // 第 4 天（持续活跃超过 24 小时且剩余 3 天 <= 3.5 天）：触发续期，issued_at 与 abs_exp 不变
    let renewed = rt
        .renewal_claims(&claims, login_at + 4 * DAY)
        .expect("must renew at <= half remaining");
    assert_eq!(renewed.issued_at, login_at);
    assert_eq!(renewed.abs_exp, Some(abs_exp));
    assert_eq!(renewed.exp, login_at + 11 * DAY);
    assert_eq!(renewed.renewed_at, Some(login_at + 4 * DAY));
    claims = renewed;

    // 刚续完后第 5 天（剩余 6 天 > 3.5 天）：不再写 Cookie
    assert!(rt.renewal_claims(&claims, login_at + 5 * DAY).is_none());

    // 模拟持续活跃到第 26 天（上一次续到第 28 天，剩余 2 天 <= 3.5 天）：续期封顶在 abs_exp（第 30 天）
    claims.exp = login_at + 28 * DAY;
    let capped = rt
        .renewal_claims(&claims, login_at + 26 * DAY)
        .expect("must cap at abs_exp");
    assert_eq!(capped.exp, abs_exp);
    assert_eq!(capped.issued_at, login_at);
    // 已贴到 abs_exp 时不再重复续期
    assert!(rt.renewal_claims(&capped, login_at + 28 * DAY).is_none());

    // 空闲超过 exp（第 12 天访问第 11 天到期的票据）：unseal 拒绝
    let idle_expired =
        StatelessSsoClaims::new("alice", login_at, login_at + 11 * DAY).with_abs_exp(abs_exp);
    let token = rt.seal(&idle_expired).unwrap();
    assert!(rt.unseal(&token, login_at + 11 * DAY + 1).is_none());

    // 超过绝对上限（第 30 天 + 1 秒）：unseal 拒绝
    let abs_token = rt.seal(&capped).unwrap();
    assert!(rt.unseal(&abs_token, abs_exp).is_none());
}

async fn boot_spoke_with_revocation(
    revoked_before: Arc<AtomicI64>,
) -> (RunningPluginHarness, Router, StatelessSsoRuntime) {
    let sso = FlySsoConfig::enabled()
        .with_stateless(true)
        .with_cookie_name(SSO_COOKIE)
        .with_cookie_domain("example.test")
        .with_login_url("https://hub.example.test/account/login")
        .with_allowed_redirect_hosts(["example.test", "*.example.test"])
        .with_shared_key(shared_key())
        .with_stateless_idle_ttl(Duration::from_secs(7 * 86_400))
        .with_stateless_max_lifetime(Duration::from_secs(30 * 86_400))
        .with_revocation_check(move |claims| {
            let water = revoked_before.load(Ordering::SeqCst);
            let iat = claims.issued_at;
            async move { water > 0 && iat <= water }
        });
    let rt = StatelessSsoRuntime::from_config(
        &sso,
        GuardName::new("user").unwrap(),
        false,
        Duration::from_secs(86_400),
    )
    .expect("runtime");

    let livecell = LivecellPlugin::new();
    let runtime = livecell.runtime();
    let running = PluginHarness::new()
        .config_override("app.key", shared_key().expose_secret())
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "required")
        .config_override("session.cookie.secure", false)
        .plugin(
            FlyAccountPlugin::stateless_spoke("/account", "/admin")
                .expect("spoke")
                .with_sso(sso)
                .with_panels_ctx(move |accounts, _ctx| {
                    Panel::new("admin", "/admin", accounts)
                        .page("", "Home", || ProtectedHome)
                        .register(&runtime)?;
                    Ok(())
                }),
        )
        .plugin(livecell)
        .boot_http(
            Router::new().route("/ok", axum::routing::get(|| async { "ok-body" })),
            None,
        )
        .await
        .expect("boot spoke");
    let router = running.http().expect("router");
    (running, router, rt)
}

#[tokio::test]
async fn spoke_renews_cookie_only_below_half_ttl_and_honors_revocation_immediately() {
    let revoked_before = Arc::new(AtomicI64::new(0));
    let (mut running, router, rt) = boot_spoke_with_revocation(Arc::clone(&revoked_before)).await;
    let now = now_unix().unwrap();

    // 1. 刚登录（剩余 6 天 > 3.5 天）：200 OK，不下发 Set-Cookie
    let fresh_claims = StatelessSsoClaims::new("alice", now - DAY, now + 6 * DAY)
        .with_abs_exp(now - DAY + 30 * DAY);
    let fresh_token = rt.seal(&fresh_claims).unwrap();
    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/ok")
                .header(header::COOKIE, format!("{SSO_COOKIE}={fresh_token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(
        extract_set_cookie_value(resp.headers(), SSO_COOKIE).is_none(),
        "cookie with > half TTL remaining must not be rewritten"
    );

    // 2. 持续活跃超过 24 小时且剩余仅 2 天（<= 3.5 天）：200 OK 且自动续期，issued_at 不变
    let login_at = now - 5 * DAY;
    let abs_exp = login_at + 30 * DAY;
    let aging_claims =
        StatelessSsoClaims::new("alice", login_at, now + 2 * DAY).with_abs_exp(abs_exp);
    let aging_token = rt.seal(&aging_claims).unwrap();
    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/ok")
                .header(header::COOKIE, format!("{SSO_COOKIE}={aging_token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let renewed_token = extract_set_cookie_value(resp.headers(), SSO_COOKIE)
        .expect("cookie with <= half TTL remaining must be renewed");
    let renewed_claims = rt.unseal(&renewed_token, now).expect("valid renewed token");
    assert_eq!(renewed_claims.issued_at, login_at);
    assert_eq!(renewed_claims.abs_exp, Some(abs_exp));
    assert!(renewed_claims.exp >= now + 7 * DAY - 2);
    assert!(renewed_claims.renewed_at.is_some());

    // 3. 推进 sso_revoked_before 超过原始 login_at：续期后的新 Cookie 也必须立即失效
    revoked_before.store(login_at + 10, Ordering::SeqCst);
    let after_revoke = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/ok")
                .header(header::COOKIE, format!("{SSO_COOKIE}={renewed_token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(after_revoke.status(), StatusCode::UNAUTHORIZED);
    assert!(
        extract_set_cookie_value(after_revoke.headers(), SSO_COOKIE).is_none(),
        "revoked request must never emit a renewed cookie"
    );

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn hub_login_does_not_redirect_loop_when_local_session_missing_or_ticket_revoked() {
    let revoked_before = Arc::new(AtomicI64::new(0));
    let revoked_flag = Arc::clone(&revoked_before);
    let accounts = Arc::new(
        FlyAccounts::new("/account", "/admin", Arc::new(Directory::default()))
            .expect("valid accounts"),
    );
    let sso = FlySsoConfig::enabled()
        .with_stateless(true)
        .with_cookie_name(SSO_COOKIE)
        .with_cookie_domain("example.test")
        .with_allowed_redirect_hosts(["example.test", "*.example.test"])
        .with_shared_key(shared_key())
        .with_revocation_check(move |claims| {
            let water = revoked_flag.load(Ordering::SeqCst);
            let iat = claims.issued_at;
            async move { water > 0 && iat <= water }
        });
    let livecell = LivecellPlugin::new();
    let runtime = livecell.runtime();

    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "required")
        .config_override("session.cookie.name", SESSION_COOKIE)
        .config_override("session.cookie.secure", false)
        .config_override("i18n.supported", json!(["en", "zh-CN"]))
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(64).unwrap(), accounts.clone())
                .with_sessions(),
        )
        .plugin(
            FlyAccountPlugin::new(accounts)
                .with_sso(sso)
                .with_panels_ctx(move |accounts, _ctx| {
                    Panel::new("admin", "/admin", accounts)
                        .page("", "Admin Home", || ProtectedHome)
                        .register(&runtime)?;
                    Ok(())
                }),
        )
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await
        .expect("boot hub");
    let router = running.http().expect("router");

    // 正常登录拿到本地 session + SSO Cookie
    let mut browser = Browser {
        router: router.clone(),
        cookie: None,
    };
    let signed_in = browser.login().await;
    assert_eq!(signed_in.status, StatusCode::SEE_OTHER);
    let cookie_header = browser
        .cookie
        .as_deref()
        .expect("hub login must issue cookies");
    let sso_val = cookie_header
        .split(';')
        .map(str::trim)
        .find_map(|pair| pair.strip_prefix(&format!("{SSO_COOKIE}=")))
        .expect("hub login must issue stateless SSO cookie")
        .to_owned();

    // 场景 A：本地 session Cookie 丢失/失效，仅残留父域 SSO Cookie 时访问 /account/login，必须渲染 200 登录页而不是 303 死循环
    let orphan_resp = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/account/login?return_to=/account/profile")
                .header(header::HOST, "hub.example.test")
                .header(header::ACCEPT, "text/html")
                .header(header::COOKIE, format!("{SSO_COOKIE}={sso_val}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        orphan_resp.status(),
        StatusCode::OK,
        "Hub /account/login without valid local session must render login form, not 303-loop"
    );

    // 场景 B：Hub 吊销水位高于当前时间导致新签 SSO 票据必然被 Spoke 拒签时，带跨站 next 访问 /account/login 必须落回 200 登录页
    let now = now_unix().unwrap();
    revoked_before.store(now + 60, Ordering::SeqCst);
    let cross_site = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/account/login?next=https://attr.example.test/")
                .header(header::HOST, "hub.example.test")
                .header(header::ACCEPT, "text/html")
                .header(header::COOKIE, cookie_header)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        cross_site.status(),
        StatusCode::OK,
        "Hub must not 303-bounce to Spoke when freshly minted SSO ticket would be rejected"
    );

    running.shutdown().await.unwrap();
}
