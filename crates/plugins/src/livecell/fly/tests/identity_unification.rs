//! Fly 后台统一至四表身份内核与 `PluginBundle` 后的回归测试：
//! 覆盖 `with_identity` 多 Realm 隔离、`with_identity_realm` 延迟绑定以及与 Security/OAuthProvider/独立 Auth 的共存与冲突检测。

use super::seaorm::{PASSWORD, TOTP_KEY, database, plugin};
use super::support::Browser;
use crate::auth::{AuthPlugin, MemoryAuthStore};
use crate::identity::compat::AuditActorStamp;
use crate::identity::{
    IdentityConfig, IdentityHandle, IdentityPlugin, IdentityService, IdentityType,
    MemoryIdentityStore, RegisterRequest, RiskCtx, UserKind,
};
use crate::livecell::{FlyAccountPlugin, FlyAccounts};
use crate::session::SessionPlugin;
use kxed_core::SecretString;
use kxed_core::crypto::{AppKey, AppKeyRing};
use kxed_core::http::Router;
use kxed_core::http::StatusCode;
use kxed_core::testing::PluginHarness;
use kxed_livecell::Viewer;
use kxed_livecell::fly::account::{AccountLogin, NewAccount};
use std::sync::Arc;

fn test_keyring() -> AppKeyRing {
    AppKeyRing::new(AppKey::from_bytes(&[9; 64]).unwrap(), Vec::new())
}

#[tokio::test]
async fn with_identity_mounts_fly_on_dedicated_realm_isolated_from_other_realms() {
    let mut cfg = IdentityConfig {
        enable_tenancy_tables: true,
        ..IdentityConfig::default()
    };
    cfg.policy.self_registration_enabled = true;
    cfg.policy.protected_manager_roles = Vec::new();
    let store = Arc::new(MemoryIdentityStore::new());
    let handle = IdentityHandle::new(IdentityService::new(store, cfg, test_keyring()).unwrap());

    // 在 customer 域注册同名不同域的 C 端账号（域隔离）。
    let (customer, _) = handle
        .register(RegisterRequest {
            realm_id: "customer".to_owned(),
            kind: UserKind::Member,
            identity_type: IdentityType::Username,
            identifier: "buyer01".to_owned(),
            scope_override: None,
            password: Some(SecretString::from(PASSWORD.to_owned())),
            display_name: Some("Buyer".to_owned()),
            preferred_locale: None,
            timezone: None,
            verified: true,
            verified_source: Some("test".to_owned()),
            is_must_rotate_password: false,
            risk: RiskCtx::default(),
            actor: AuditActorStamp::system(),
        })
        .await
        .unwrap();

    let fly = FlyAccountPlugin::with_identity(handle.clone(), "staff", "/account", "/admin")
        .expect("with_identity constructs FlyAccountPlugin");
    let accounts = fly.accounts().clone();
    let auth = AuthPlugin::new()
        .with_store(MemoryAuthStore::new(64).unwrap(), accounts.clone())
        .with_sessions();

    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .plugin(SessionPlugin::new())
        .plugin(auth)
        .plugin(fly)
        .boot()
        .await
        .unwrap();

    let admin = accounts.admin().unwrap();
    let staff_id = admin
        .create_user(NewAccount {
            username: "staff01",
            display_name: "Staff One",
            password: PASSWORD,
        })
        .await
        .unwrap();

    let service = accounts.service().unwrap();
    assert!(matches!(
        service.login("staff01", PASSWORD, None).await,
        Ok(AccountLogin::Authenticated(p)) if p.subject == staff_id.to_string()
    ));
    // customer 域账号不能登录到 staff 域后台，也不能通过 staff 域会话核验。
    assert!(service.login("buyer01", PASSWORD, None).await.is_err());
    let customer_viewer = Viewer::authenticated(customer.id.to_string()).with_guard("user");
    assert!(
        !service
            .is_session_valid(&customer_viewer, &customer.security_stamp)
            .await
            .unwrap()
    );

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn with_identity_realm_attaches_to_identity_plugin_handle_from_app_state() {
    let mut cfg = IdentityConfig {
        enable_tenancy_tables: true,
        ..IdentityConfig::default()
    };
    cfg.policy.self_registration_enabled = true;
    cfg.policy.protected_manager_roles = Vec::new();
    let identity = IdentityPlugin::with_memory()
        .with_config(cfg)
        .with_keyring(test_keyring())
        .with_tenancy()
        .without_routes();

    let fly = FlyAccountPlugin::with_identity_realm("staff", "/account", "/admin")
        .expect("with_identity_realm constructs deferred FlyAccountPlugin");
    let accounts = fly.accounts().clone();
    let auth = AuthPlugin::new()
        .with_store(MemoryAuthStore::new(64).unwrap(), accounts.clone())
        .with_sessions();

    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .plugin(identity)
        .plugin(SessionPlugin::new())
        .plugin(auth)
        .plugin(fly)
        .boot_http(Router::new(), None)
        .await
        .unwrap();

    let admin = accounts.admin().unwrap();
    let id = admin
        .create_user(NewAccount {
            username: "ops_alice",
            display_name: "Ops Alice",
            password: PASSWORD,
        })
        .await
        .unwrap();

    let shared_handle = running.require_state::<IdentityHandle>().unwrap();
    let loaded = shared_handle
        .store()
        .find_user_by_id(id)
        .await
        .unwrap()
        .expect("user exists in shared IdentityPlugin store");
    assert_eq!(loaded.realm_id, "staff");

    let mut browser = Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    let page = browser.get("/account/login").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.html);
    let reply = browser
        .post(
            "/account/login",
            &page.csrf(),
            &[("username", "ops_alice"), ("password", PASSWORD)],
        )
        .await;
    assert_eq!(reply.location.as_deref(), Some("/admin"));
    running.shutdown().await.unwrap();
}

#[cfg(feature = "security")]
#[tokio::test]
async fn seaorm_bundle_coexists_with_security_plugin_csrf_without_403_conflict() {
    use kxed_core::http::body::Body;
    use kxed_core::http::{Request, header};

    let mut running = database()
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .plugin(crate::security::SecurityPlugin::new())
        .bundle(plugin())
        .boot_http(Router::new(), None)
        .await
        .unwrap();

    let accounts = running.require_state::<FlyAccounts>().unwrap();
    accounts
        .admin()
        .unwrap()
        .create_user(NewAccount {
            username: "sec_user",
            display_name: "Sec User",
            password: PASSWORD,
        })
        .await
        .unwrap();

    let mut browser = Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    let page = browser.get("/account/login").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.html);
    let body = format!("csrf={}&username=sec_user&password={PASSWORD}", page.csrf());
    let req = Request::builder()
        .method("POST")
        .uri("/account/login")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::COOKIE, browser.cookie.as_deref().unwrap())
        .header("sec-fetch-site", "same-origin")
        .body(Body::from(body))
        .unwrap();
    let resp = browser.router.clone().call_oneshot(req).await;
    assert_eq!(resp.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        resp.headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok()),
        Some("/account/profile")
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn seaorm_bundle_rejects_duplicate_standalone_auth_plugin_at_build() {
    let err = database()
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .plugin(AuthPlugin::new())
        .bundle(plugin())
        .boot()
        .await
        .err()
        .expect("registering standalone AuthPlugin alongside Fly seaorm bundle must fail")
        .to_string();
    assert!(
        err.contains("AuthPlugin") || err.contains("duplicate") || err.contains("already"),
        "{err}"
    );
}

#[cfg(feature = "auth-oauth-provider")]
#[tokio::test]
async fn seaorm_bundle_coexists_with_oauth_provider_preserving_anonymous_paths() {
    use crate::auth::provider::{
        AuthenticatedSubject, LogoutOutcome, OAuthProviderPlugin, OAuthSubjectSource,
        SubjectClaims, SubjectFuture,
    };
    use kxed_core::http::{Extensions, HeaderMap};

    struct EmptySubjects;
    impl OAuthSubjectSource for EmptySubjects {
        fn resolve_session<'a>(
            &'a self,
            _headers: &'a HeaderMap,
            _extensions: &'a Extensions,
        ) -> SubjectFuture<'a, Option<AuthenticatedSubject>> {
            Box::pin(async { Ok(None) })
        }

        fn login_redirect_url(&self, authorize_return_to: &str, _force_login: bool) -> String {
            format!("/account/login?next={authorize_return_to}")
        }

        fn load_subject_claims<'a>(
            &'a self,
            _subject: &'a str,
            _scopes: &'a [String],
            _client_id: &'a str,
        ) -> SubjectFuture<'a, Option<SubjectClaims>> {
            Box::pin(async { Ok(None) })
        }

        fn end_local_session<'a>(
            &'a self,
            _headers: &'a HeaderMap,
            _extensions: &'a Extensions,
            _subject: &'a str,
            _sid: Option<&'a str>,
        ) -> SubjectFuture<'a, LogoutOutcome> {
            Box::pin(async { Ok(LogoutOutcome::default()) })
        }
    }

    let mut running = database()
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .bundle(plugin())
        .plugin(OAuthProviderPlugin::new(EmptySubjects))
        .boot_http(Router::new(), None)
        .await
        .unwrap();

    let mut browser = Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    let page = browser.get("/account/login").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.html);
    running.shutdown().await.unwrap();
}
