//! `FlyAccountPlugin::seaorm` 的一站式合同：缺 `SeaOrmPlugin` 或 `fly.accounts.totp_key` 时预检与启动给出同一结论；
//! start 用 `SeaOrmPlugin` 的连接自建账户 service 再交给 `with_panels`，回调失败时启动回滚；成员角色缺省就是账户 guard 的 `Grants`。

use super::support::Browser;
use crate::{AppCtxLivecell, FlyAccountPlugin, FlyAccounts, FlyDatabaseAccountPlugin};
use axum::http::StatusCode;
use kxed_core::access::{GuardAccess, GuardAccessRegistry};
use kxed_core::plugin::{Plugin, PluginId, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ExposeSecret, GuardName, Identity};
use kxed_livecell::Viewer;
use kxed_livecell_fly::account::{AccountLogin, AccountPrincipal, AccountService, NewAccount};
use kxed_livecell_fly::seaorm::SeaOrmAccountService;
use kxed_plugin_auth::{
    AppCtxAuth, AuthError, AuthPrincipal, LoginOptions, TotpSecret, TwoFactorAccounts,
    TOTP_STEP_SECONDS,
};
use kxed_plugin_seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
use kxed_plugin_seaorm::{MigrationLock, SeaOrmPlugin};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

const TOTP_KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const PASSWORD: &str = "seaorm-entry-password";

struct Migrator;

impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        SeaOrmAccountService::migrations()
    }
}

fn plugin() -> FlyDatabaseAccountPlugin {
    FlyAccountPlugin::seaorm("/account", "/t/{tenant}/admin").unwrap()
}

fn database() -> PluginHarness {
    PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("fly.tests")))
}

fn preflight(overrides: &[(&str, &str)], registered: Vec<PluginId>) -> Result<(), String> {
    let mut loader = ConfigLoader::testing();
    for (key, value) in overrides {
        loader = loader.with_override(key, *value).unwrap();
    }
    let probe = ProcessLocalProbe::new(
        loader.load().map_err(|error| error.to_string())?,
        registered,
    );
    plugin()
        .check_config(&probe)
        .map_err(|error| error.to_string())
}

async fn boot_error(harness: PluginHarness) -> String {
    harness
        .boot()
        .await
        .err()
        .expect("boot must fail")
        .to_string()
}

#[tokio::test]
async fn a_missing_seaorm_plugin_or_totp_key_fails_the_check_and_start_alike() {
    let key = [("fly.accounts.totp_key", TOTP_KEY)];
    let checked = preflight(&key, Vec::new()).expect_err("no SeaOrmPlugin");
    let started = boot_error(
        PluginHarness::new()
            .config_override("fly.accounts.totp_key", TOTP_KEY)
            .plugin(plugin()),
    )
    .await;
    for message in [&checked, &started] {
        assert!(message.contains("require SeaOrmPlugin"), "{message}");
    }

    let seaorm = || vec![PluginId::of::<SeaOrmPlugin>()];
    let checked = preflight(&[], seaorm()).expect_err("no totp_key");
    let started = boot_error(database().plugin(plugin())).await;
    for message in [&checked, &started] {
        assert!(message.contains("fly.accounts.totp_key"), "{message}");
    }

    let malformed = [("fly.accounts.totp_key", "not-a-hex-secret")];
    let checked = preflight(&malformed, seaorm()).expect_err("malformed totp_key");
    assert!(checked.contains("64 hexadecimal"), "{checked}");
    assert!(!checked.contains("not-a-hex-secret"), "{checked}");
    preflight(&key, seaorm()).expect("SeaOrmPlugin and a valid key pass");
    let app_key = format!("{}AQ==", "AQEB".repeat(21));
    preflight(&[("app.key", app_key.as_str())], seaorm())
        .expect("without totp_key the TOTP key is derived from app.key");
    let orphan = [("fly.accounts.previous_totp_keys", TOTP_KEY)];
    assert!(preflight(&orphan, seaorm()).is_err());
}

/// `with_panels` 拿到的账户句柄已经接上自建的 service：开户、加成员与按租户读角色都可用，Auth 的授权来源判的就是成员角色。
#[tokio::test]
async fn start_builds_the_service_and_member_roles_become_grants() {
    let handed: Arc<Mutex<Option<Arc<FlyAccounts>>>> = Arc::default();
    let slot = handed.clone();
    let plugin = plugin().with_panels(move |ready| {
        *slot.lock().unwrap() = Some(ready.accounts());
        let _ = ready.connection();
        Ok(())
    });
    let mut running = database()
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .plugin(plugin)
        .boot()
        .await
        .unwrap();
    let accounts = handed.lock().unwrap().clone().expect("panels ran in start");
    let admin = accounts.admin().unwrap();
    admin.create_tenant("acme", "Acme").await.unwrap();
    let account = NewAccount {
        username: "alice",
        display_name: "Alice",
        password: "seaorm-entry-password",
    };
    let alice = admin.create_user(account).await.unwrap();
    admin.add_member(alice, "acme", "admin").await.unwrap();

    let viewer = Viewer::authenticated(alice.to_string()).with_tenant("acme");
    assert_eq!(
        accounts.member_role(&viewer).await.unwrap().as_deref(),
        Some("admin")
    );
    let registry = running.require_state::<GuardAccessRegistry>().unwrap();
    let identity = |tenant: &str| {
        Identity::new(
            GuardName::new("user").unwrap(),
            alice.to_string(),
            "session",
        )
        .unwrap()
        .with_tenant(tenant)
        .unwrap()
    };
    let granted = registry.grants(&identity("acme")).await.unwrap();
    assert!(granted.has_role("admin"));
    let elsewhere = accounts.grants(&identity("globex")).await.unwrap();
    assert!(!elsewhere.has_role("admin"));
    running.shutdown().await.unwrap();
}

/// JSON 登录从 `service().login` 起：没启用 TOTP 的账户直接签发，启用了的经 challenge 与 `FlyTwoFactor` 验码；
/// 租户经 `with_tenant` 进 token，签发时按成员资格核对，角色随之可用；账户停用后签过的 challenge 作废。
#[tokio::test]
async fn json_login_runs_from_the_password_step_through_both_branches() {
    let handed: Arc<Mutex<Option<Arc<FlyAccounts>>>> = Arc::default();
    let slot = handed.clone();
    let plugin = plugin().with_panels(move |ready| {
        *slot.lock().unwrap() = Some(ready.accounts());
        Ok(())
    });
    let app_key = format!("{}AQ==", "AQEB".repeat(21));
    let mut running = database()
        .config_override("app.key", app_key.as_str())
        .plugin(plugin)
        .boot()
        .await
        .unwrap();
    let accounts = handed.lock().unwrap().clone().expect("panels ran in start");
    let admin = accounts.admin().unwrap();
    admin.create_tenant("acme", "Acme").await.unwrap();
    let mut ids = Vec::new();
    for username in ["erin", "dave"] {
        let account = NewAccount {
            username,
            display_name: username,
            password: PASSWORD,
        };
        let id = admin.create_user(account).await.unwrap();
        admin.add_member(id, "acme", "admin").await.unwrap();
        ids.push(id);
    }
    let secret = TotpSecret::from_bytes(b"kxed-fly-json-second").unwrap();
    admin.import_totp(ids[1], secret.as_bytes()).await.unwrap();

    let factors = running.app().fly_two_factor().unwrap();
    let guard = factors.guard().as_str();
    assert_eq!(guard, running.app().default_guard().unwrap().as_str());
    let sessions = factors.auth_sessions(running.app()).unwrap();
    assert!(Arc::ptr_eq(
        &sessions,
        &running.app().auth_sessions_of(guard).unwrap()
    ));
    let login = factors.two_factor_login(running.app()).unwrap();
    let service = factors.service();
    let signed = |account: AccountPrincipal, tenant: &str| {
        AuthPrincipal::new(account.subject)
            .with_security_stamp(account.security_stamp)
            .with_tenant(tenant)
    };

    let AccountLogin::Authenticated(erin) = service.login("erin", PASSWORD, None).await.unwrap()
    else {
        panic!("an account without TOTP signs in at the password step");
    };
    let outsider = sessions
        .issue_token(signed(erin.clone(), "globex"), LoginOptions::default())
        .await
        .err();
    assert!(
        matches!(outsider, Some(AuthError::Unauthorized)),
        "{outsider:?}"
    );
    sessions
        .issue_token(signed(erin, "acme"), LoginOptions::default())
        .await
        .unwrap();

    let AccountLogin::Challenge(pending) = service.login("dave", PASSWORD, None).await.unwrap()
    else {
        panic!("an account with TOTP gets a challenge");
    };
    let challenge = login.challenge(&signed(pending, "acme")).unwrap();
    let named = running.app().two_factor_login_of(guard).unwrap();
    assert!(named.open(&challenge).is_ok(), "signed under the guard");
    let now = kxed_core::clock::now().duration_since(UNIX_EPOCH).unwrap();
    let code = secret.code(now.as_secs() as i64 / TOTP_STEP_SECONDS);
    let verified = login
        .open(&challenge)
        .unwrap()
        .verify(&*factors, &code)
        .await
        .unwrap();
    assert_eq!(
        factors.security_stamp(&verified.subject).await.unwrap(),
        verified.security_stamp
    );
    let issued = sessions
        .issue_token(verified, LoginOptions::default())
        .await
        .unwrap();
    let identity = sessions
        .authenticate_token(issued.token.expose_secret())
        .await
        .unwrap();
    assert_eq!(identity.tenant(), Some("acme"));
    let registry = running.require_state::<GuardAccessRegistry>().unwrap();
    assert!(registry.grants(&identity).await.unwrap().has_role("admin"));
    let replay = login
        .open(&challenge)
        .unwrap()
        .verify(&*factors, &code)
        .await
        .unwrap_err();
    assert_eq!(replay.code(), Some("invalid_two_factor"));

    admin.set_disabled(ids[1], true).await.unwrap();
    let voided = login
        .open(&challenge)
        .unwrap()
        .verify(&*factors, "000000")
        .await
        .unwrap_err();
    assert_eq!(voided.code(), Some("invalid_login_challenge"));
    running.shutdown().await.unwrap();
}

/// 真实 SeaORM service 上，登录中的账户被停用或删除后，下一次账户表单提交是 401 `SignedOut`，链接到登录页。
#[tokio::test]
async fn a_disabled_or_deleted_account_ends_the_sign_in_on_the_next_form() {
    for delete in [false, true] {
        let mut running = database()
            .config_override("fly.accounts.totp_key", TOTP_KEY)
            .plugin(plugin())
            .boot_http(axum::Router::new(), None)
            .await
            .unwrap();
        let accounts = running.require_state::<FlyAccounts>().unwrap();
        let admin = accounts.admin().unwrap();
        let account = NewAccount {
            username: "frank",
            display_name: "Frank",
            password: PASSWORD,
        };
        let id = admin.create_user(account).await.unwrap();
        let mut browser = Browser {
            router: running.http().unwrap(),
            cookie: None,
        };
        let page = browser.get("/account/login").await;
        let credentials = [("username", "frank"), ("password", PASSWORD)];
        let signed_in = browser
            .post("/account/login", &page.csrf(), &credentials)
            .await;
        assert_eq!(signed_in.location.as_deref(), Some("/account/profile"));
        let profile = browser.get("/account/profile").await;
        assert_eq!(profile.status, StatusCode::OK, "{}", profile.html);
        if delete {
            admin.delete_user(id).await.unwrap();
        } else {
            admin.set_disabled(id, true).await.unwrap();
        }
        let fields = [("display_name", "Frank")];
        let ended = browser
            .post("/account/profile", &profile.csrf(), &fields)
            .await;
        assert_eq!(ended.status, StatusCode::UNAUTHORIZED, "{delete}");
        assert!(
            ended.html.contains("Your sign-in has ended"),
            "{}",
            ended.html
        );
        assert!(
            ended.html.contains("href=\"/account/login\""),
            "{}",
            ended.html
        );
        running.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn a_failing_panels_callback_fails_start_and_rolls_the_accounts_back() {
    let handed: Arc<Mutex<Option<Arc<FlyAccounts>>>> = Arc::default();
    let slot = handed.clone();
    let plugin = plugin().with_panels(move |ready| {
        *slot.lock().unwrap() = Some(ready.accounts());
        Err("the order store could not be built".into())
    });
    let message = boot_error(
        database()
            .config_override("fly.accounts.totp_key", TOTP_KEY)
            .plugin(plugin),
    )
    .await;
    assert!(message.contains("Fly panels: the order store"), "{message}");
    let accounts = handed.lock().unwrap().clone().expect("panels ran in start");
    assert!(
        accounts.installed().is_err(),
        "rollback uninstalls the account routes"
    );
}
