//! Identity 与 Fly 后台登录端到端回归测试的公共夹具。

mod credential_backoff;
mod faulty_store;
mod login_identifiers;
#[cfg(feature = "auth-oauth-provider")]
mod oidc_session;
mod password_and_totp;

use super::support::Browser;
use crate::auth::{AuthPlugin, MemoryAuthStore, TotpSecret};
use crate::identity::compat::AuditActorStamp;
use crate::identity::config::{IdentityConfig, IdentityRule, RealmConfig};
use crate::identity::hooks::RiskCtx;
use crate::identity::model::{IdentityType, User, UserKind};
use crate::identity::service::IdentityHandle;
use crate::identity::types::RegisterRequest;
use crate::livecell::{FlyAccountPlugin, LivecellPlugin, Tenancy};
use crate::session::SessionPlugin;
use kxed_core::crypto::{AppKey, AppKeyRing};
use kxed_core::http::Router;
use kxed_core::http::body::Body;
use kxed_core::http::{Request, StatusCode, header};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{ExposeSecret, SecretString};
use kxed_livecell::fly::Panel;
use kxed_livecell::{ComponentEvent, EventCtx, LiveComponent, LiveResult, RenderCtx, RenderSsr};
use serde_json::json;

pub(super) const PASSWORD: &str = "StaffStrong#2026";
pub(super) const NEW_PASSWORD: &str = "StaffRotated#2026!";

pub(super) struct AdminHome;

impl LiveComponent for AdminHome {
    async fn event(&mut self, _: ComponentEvent, _: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, _: RenderCtx<'_>) -> impl RenderSsr {
        "admin-panel-ok"
    }
}

pub(super) fn test_keyring() -> AppKeyRing {
    let raw: [u8; 64] = std::array::from_fn(|i| (i as u8).wrapping_mul(17).wrapping_add(5));
    AppKeyRing::new(AppKey::from_bytes(&raw).unwrap(), None)
}

pub(super) fn staff_config(enable_employee_no: bool) -> IdentityConfig {
    let mut cfg = IdentityConfig {
        default_realm: "staff".to_owned(),
        ..IdentityConfig::default()
    };
    cfg.policy.self_registration_enabled = false;
    cfg.policy.credentials.totp.enabled = true;
    let mut realm = RealmConfig::new("staff");
    if enable_employee_no {
        realm.identity_rules.insert(
            "employee_no".to_owned(),
            IdentityRule::employee_no_default(),
        );
    }
    cfg.policy.realms.insert("staff".to_owned(), realm);
    cfg
}

pub(super) async fn seed_staff(handle: &IdentityHandle, username: &str, must_rotate: bool) -> User {
    handle
        .register_by_admin(RegisterRequest {
            realm_id: "staff".to_owned(),
            kind: UserKind::Staff,
            identity_type: IdentityType::Username,
            identifier: username.to_owned(),
            scope_override: None,
            password: Some(SecretString::from(PASSWORD.to_owned())),
            display_name: Some(username.to_owned()),
            preferred_locale: None,
            timezone: None,
            verified: true,
            verified_source: Some("seed".to_owned()),
            is_must_rotate_password: must_rotate,
            risk: RiskCtx::default(),
            actor: AuditActorStamp::system(),
        })
        .await
        .unwrap()
        .0
}

pub(super) async fn enroll_totp(handle: &IdentityHandle, user_id: i64, label: &str) -> TotpSecret {
    let actor = AuditActorStamp::system();
    let out = handle
        .begin_totp_enrollment(user_id, label, &actor)
        .await
        .unwrap();
    let secret = TotpSecret::from_base32(out.secret_base32.expose_secret()).unwrap();
    let step = time::OffsetDateTime::now_utc().unix_timestamp() / 30;
    handle
        .confirm_totp_enrollment(user_id, &secret.code(step - 1), &actor)
        .await
        .unwrap();
    secret
}

pub(super) async fn boot_fly_with_identity(
    handle: IdentityHandle,
) -> (RunningPluginHarness, Browser) {
    let fly = FlyAccountPlugin::with_identity(handle, "staff", "/account", "/admin")
        .unwrap()
        .with_tenancy(Tenancy::Single);
    let accounts = fly.accounts().clone();
    let auth = AuthPlugin::new()
        .with_store(MemoryAuthStore::new(128).unwrap(), accounts.clone())
        .with_sessions();
    let livecell = LivecellPlugin::new();
    Panel::new("admin", "/admin", accounts)
        .page("home", "Home", || AdminHome)
        .register(&livecell.runtime())
        .unwrap();
    let running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "anonymous")
        .config_override("session.cookie.secure", json!(false))
        .config_override("fly.accounts.tenancy", "single")
        .plugin(SessionPlugin::new())
        .plugin(auth)
        .plugin(livecell)
        .plugin(fly)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let browser = Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    (running, browser)
}

pub(super) async fn get_admin_html(browser: &Browser) -> (StatusCode, Option<String>) {
    let cookie = browser.cookie.as_deref().unwrap_or("");
    let req = Request::builder()
        .method("GET")
        .uri("/admin/home")
        .header(header::ACCEPT, "text/html,application/xhtml+xml")
        .header("sec-fetch-mode", "navigate")
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap();
    let resp = browser.router.clone().call_oneshot(req).await;
    let status = resp.status();
    let loc = resp
        .headers()
        .get(header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    (status, loc)
}
