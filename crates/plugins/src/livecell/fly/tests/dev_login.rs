use super::support::Fixture;
use crate::auth::{AuthPlugin, MemoryAuthStore};
use crate::livecell::fly::dev_login::{active_dev_login, check_dev_only_options};
use crate::livecell::{
    FlyAccountConfig, FlyAccountPlugin, FlyAccounts, FlyDevLoginConfig, LivecellPlugin,
};
use crate::session::SessionPlugin;
use kxed_core::ConfigSection;
use kxed_core::http::Router;
use kxed_core::testing::PluginHarness;
use serde_json::json;
use std::sync::Arc;

#[test]
fn dev_login_debug_redacts_password() {
    let config = FlyDevLoginConfig {
        username: "admin".to_owned(),
        password: "super-secret-dev-password".to_owned(),
    };
    let rendered = format!("{config:?}");
    assert!(rendered.contains("admin"), "{rendered}");
    assert!(rendered.contains("[REDACTED]"), "{rendered}");
    assert!(
        !rendered.contains("super-secret-dev-password"),
        "password leaked in Debug: {rendered}"
    );
}

#[test]
fn dev_only_options_reject_non_local_and_release_builds() {
    let mut lowered_json = FlyAccountConfig::defaults();
    lowered_json["min_password_chars"] = json!(6);
    let lowered: FlyAccountConfig = serde_json::from_value(lowered_json).unwrap();
    lowered.validate().unwrap();

    check_dev_only_options(&lowered, "local", true).unwrap();
    let err = check_dev_only_options(&lowered, "production", true).unwrap_err();
    assert!(err.to_string().contains("KXED_ENV=local"), "{err}");
    let err = check_dev_only_options(&lowered, "test", true).unwrap_err();
    assert!(err.to_string().contains("KXED_ENV=local"), "{err}");
    let err = check_dev_only_options(&lowered, "local", false).unwrap_err();
    assert!(err.to_string().contains("release"), "{err}");

    let mut dev_login_json = FlyAccountConfig::defaults();
    dev_login_json["dev_login"] = json!({
        "username": "dev-admin",
        "password": "dev-password"
    });
    let dev_login: FlyAccountConfig = serde_json::from_value(dev_login_json).unwrap();
    dev_login.validate().unwrap();

    check_dev_only_options(&dev_login, "local", true).unwrap();
    assert!(active_dev_login(&dev_login, "local", true).is_some());
    assert!(active_dev_login(&dev_login, "local", false).is_none());
    assert!(active_dev_login(&dev_login, "production", true).is_none());

    let err = check_dev_only_options(&dev_login, "staging", true).unwrap_err();
    assert!(err.to_string().contains("KXED_ENV=local"), "{err}");
    let err = check_dev_only_options(&dev_login, "local", false).unwrap_err();
    assert!(err.to_string().contains("release"), "{err}");

    // min_password_chars >= 12 在生产与 release 下允许
    let mut stricter_json = FlyAccountConfig::defaults();
    stricter_json["min_password_chars"] = json!(16);
    let stricter: FlyAccountConfig = serde_json::from_value(stricter_json).unwrap();
    stricter.validate().unwrap();
    check_dev_only_options(&stricter, "production", false).unwrap();

    // min_password_chars = 0 被 validate 拒绝
    let mut zero_json = FlyAccountConfig::defaults();
    zero_json["min_password_chars"] = json!(0);
    let zero: FlyAccountConfig = serde_json::from_value(zero_json).unwrap();
    assert!(zero.validate().is_err());
}

#[tokio::test]
async fn login_page_prefills_credentials_without_a_banner_in_local_debug_mode() {
    let store = Arc::new(MemoryAuthStore::new(64).unwrap());
    let directory = Arc::new(super::service::Directory::default());
    let accounts = Arc::new(FlyAccounts::new("/account", "/work", directory).unwrap());
    let livecell = LivecellPlugin::new();
    let mut running = PluginHarness::new()
        .environment("local")
        .config_override("i18n.supported", json!(["en", "zh-CN"]))
        .config_override("fly.accounts.dev_login.username", "alice")
        .config_override("fly.accounts.dev_login.password", "dev-pass-123")
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(store, accounts.clone())
                .with_sessions(),
        )
        .plugin(FlyAccountPlugin::new(accounts))
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await
        .unwrap();

    let mut browser = super::support::Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    let en = browser.get("/account/login").await;
    assert_eq!(en.status, kxed_core::http::StatusCode::OK);
    assert!(en.html.contains("value=\"alice\""), "{}", en.html);
    assert!(en.html.contains("value=\"dev-pass-123\""), "{}", en.html);
    assert!(!en.html.contains("role=\"alert\""), "{}", en.html);

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn login_page_without_dev_login_has_no_password_value() {
    let mut fixture = Fixture::boot().await;
    let reply = fixture.browser.get("/account/login").await;
    assert_eq!(reply.status, kxed_core::http::StatusCode::OK);
    let password_input = reply
        .html
        .split("<input")
        .filter_map(|part| part.split_once('>'))
        .map(|(tag, _)| tag)
        .find(|tag| tag.contains("name=\"password\""))
        .expect("password input");
    assert!(
        !password_input.contains("value="),
        "password input should not carry value by default: {password_input}"
    );
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn non_local_environment_rejects_dev_login_at_startup() {
    let store = Arc::new(MemoryAuthStore::new(64).unwrap());
    let directory = Arc::new(super::service::Directory::default());
    let accounts = Arc::new(FlyAccounts::new("/account", "/work", directory).unwrap());
    let err = match PluginHarness::new()
        .environment("production")
        .config_override("fly.accounts.dev_login.username", "alice")
        .config_override("fly.accounts.dev_login.password", "dev-pass-123")
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(store, accounts.clone())
                .with_sessions(),
        )
        .plugin(FlyAccountPlugin::new(accounts))
        .plugin(LivecellPlugin::new())
        .boot_http(Router::new(), None)
        .await
    {
        Ok(_) => panic!("expected startup rejection in production"),
        Err(err) => err,
    };
    assert!(err.to_string().contains("KXED_ENV=local"), "{err}");
}

#[cfg(all(
    feature = "livecell-fly-seaorm",
    feature = "seaorm-sqlite",
    feature = "seaorm-migration"
))]
#[tokio::test]
async fn seaorm_min_password_chars_override_enforces_configured_length() {
    use crate::livecell::FlyAccounts;
    use kxed_livecell::fly::account::NewAccount;

    let mut running = super::seaorm::database()
        .environment("local")
        .config_override("fly.accounts.totp_key", super::seaorm::TOTP_KEY)
        .config_override("fly.accounts.min_password_chars", 6)
        .bundle(super::seaorm::plugin())
        .boot()
        .await
        .unwrap();
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    assert_eq!(admin.min_password_chars(), 6);

    let too_short = admin
        .create_user(NewAccount {
            username: "short",
            display_name: "Short",
            password: "12345",
        })
        .await
        .unwrap_err();
    assert_eq!(too_short.code(), Some("password_too_short"));

    let user_id = admin
        .create_user(NewAccount {
            username: "localdev",
            display_name: "Local Dev",
            password: "123456",
        })
        .await
        .unwrap();

    // 重置密码同样遵循 6 位规则
    let reset_short = admin
        .set_password(user_id, "12345".into())
        .await
        .unwrap_err();
    assert_eq!(reset_short.code(), Some("password_too_short"));
    admin.set_password(user_id, "654321".into()).await.unwrap();
    running.shutdown().await.unwrap();
}
