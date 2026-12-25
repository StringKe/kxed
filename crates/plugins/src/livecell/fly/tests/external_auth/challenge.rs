use super::service::{ChallengeSsoService, SsoAccountService};
use super::{sso_begin_challenge, sso_begin_direct, sso_login, who};
use crate::auth::{AuthPlugin, MemoryAuthStore};
use crate::livecell::fly::tests::support::Browser;
use crate::livecell::{FlyAccountPlugin, FlyAccounts};
use crate::session::SessionPlugin;
use kxed_core::http::Router;
use kxed_core::http::StatusCode;
use kxed_core::http::router::{get, post};
use kxed_core::testing::PluginHarness;
use std::sync::Arc;

#[tokio::test]
async fn begin_principal_login_and_external_login_path_validation() {
    let service = Arc::new(ChallengeSsoService::new("654321"));
    let accounts = Arc::new(FlyAccounts::new("/admin", "/t/{tenant}/work", service).unwrap());
    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "anonymous")
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(128).unwrap(), accounts.clone())
                .with_sessions(),
        )
        .plugin(FlyAccountPlugin::new(accounts.clone()).with_external_login("/sso/login"))
        .boot_http(
            Router::new()
                .route("/sso/login", get(sso_login))
                .route("/sso/direct", post(sso_begin_direct))
                .route("/sso/challenge", post(sso_begin_challenge))
                .route("/who", get(who)),
            None,
        )
        .await
        .unwrap();

    let mut direct_browser = Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    assert_eq!(
        direct_browser.get("/admin/login").await.status,
        StatusCode::NOT_FOUND
    );
    let direct = direct_browser.post("/sso/direct", "", &[]).await;
    assert_eq!(direct.status, StatusCode::OK);
    assert!(
        direct.html.contains("\"authenticated\":true"),
        "{}",
        direct.html
    );
    assert!(
        direct_browser
            .get("/who")
            .await
            .html
            .contains("\"subject\":\"alice-sso\"")
    );

    let mut challenge_browser = Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    let begun = challenge_browser.post("/sso/challenge", "", &[]).await;
    assert_eq!(begun.status, StatusCode::OK);
    assert!(
        begun.html.contains("\"authenticated\":false"),
        "{}",
        begun.html
    );
    assert!(
        challenge_browser
            .get("/who")
            .await
            .html
            .contains("\"subject\":null")
    );

    let challenge_page = challenge_browser.get("/admin/challenge").await;
    assert_eq!(
        challenge_page.status,
        StatusCode::OK,
        "{}",
        challenge_page.html
    );
    let verified = challenge_browser
        .post(
            "/admin/challenge",
            &challenge_page.csrf(),
            &[("code", "654321")],
        )
        .await;
    assert_eq!(verified.status, StatusCode::SEE_OTHER);
    assert!(
        challenge_browser
            .get("/who")
            .await
            .html
            .contains("\"subject\":\"alice-sso\"")
    );
    running.shutdown().await.unwrap();

    for invalid in [
        "https://evil.test/login",
        "//evil.test/login",
        "/",
        "/sso/login/",
        "/sso/login?next=1",
        "/sso/../admin",
        "/登录",
    ] {
        let accounts =
            Arc::new(FlyAccounts::new("/admin", "/dashboard", SsoAccountService::new()).unwrap());
        let err = PluginHarness::new()
            .plugin(SessionPlugin::new())
            .plugin(
                AuthPlugin::new()
                    .with_store(MemoryAuthStore::new(16).unwrap(), accounts.clone())
                    .with_sessions(),
            )
            .plugin(FlyAccountPlugin::new(accounts).with_external_login(invalid))
            .boot()
            .await
            .err()
            .unwrap_or_else(|| panic!("{invalid:?} must be rejected"));
        assert!(err.is_configuration(), "{invalid:?}: {err}");
    }
}
