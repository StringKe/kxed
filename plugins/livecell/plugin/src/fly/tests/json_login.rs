//! Fly 账户的 JSON 两步登录：`ctx.fly_two_factor()?` 的 `login`、`verify` 与 `auth_sessions` 在 `seaorm` 与 `database` 两种接线上都可用，
//! 读写的是 `FlyAccounts` 那一份账户 service（SeaORM 参考实现或应用自己的实现），guard 只在 `FlyAccounts::with_guard` 写一次。

use super::commands::scratch;
use super::seaorm::{database, plugin, Migrator, PASSWORD, TOTP_KEY};
use super::service::Directory;
use crate::{AppCtxLivecell, FlyAccountPlugin, FlyAccounts};
use axum::http::StatusCode;
use kxed_core::access::GuardAccessRegistry;
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, ExposeSecret, SecretString};
use kxed_livecell_fly::account::NewAccount;
use kxed_livecell_fly::seaorm::account::TotpKey;
use kxed_livecell_fly::seaorm::SeaOrmAccountService;
use kxed_plugin_auth::{
    AppCtxAuth, AuthError, LoginOptions, LoginStep, TotpSecret, TOTP_STEP_SECONDS,
};
use kxed_plugin_seaorm::sea_orm::Database;
use kxed_plugin_seaorm::{MigrationLock, SeaOrmPlugin};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

fn password(text: &str) -> SecretString {
    SecretString::from(text)
}

/// 两个句柄背后是同一个 service 对象，网页登录与 JSON 登录因此只有一个密码运算名额池。
fn same_service(app: &AppCtx, accounts: &FlyAccounts) {
    let factors = app.fly_two_factor().unwrap();
    let panel = accounts.service().unwrap();
    assert!(std::ptr::eq(factors.service().unwrap(), panel));
}

/// 没启用 TOTP 的账户直接签发，启用了的拿到 challenge、经 `verify` 验码；租户随 principal 进 token，
/// 签发时按成员资格核对，角色随之可用；账户停用后签过的 challenge 作废。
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

    let app = running.app();
    same_service(app, &accounts);
    let factors = app.fly_two_factor().unwrap();
    let guard = factors.guard().as_str();
    assert_eq!(guard, app.default_guard().unwrap().as_str());
    let sessions = factors.auth_sessions();
    assert!(Arc::ptr_eq(
        &sessions,
        &app.auth_sessions_of(guard).unwrap()
    ));

    let refused = factors
        .login("erin", password("not-the-password"), Some("acme"))
        .await
        .expect_err("a wrong password is refused");
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(refused.code(), Some("invalid_credentials"));

    let step = factors
        .login("erin", password(PASSWORD), Some("acme"))
        .await;
    let Ok(LoginStep::Authenticated(erin)) = step else {
        panic!("an account without TOTP signs in at the password step");
    };
    assert_eq!(erin.tenant.as_deref(), Some("acme"));
    let outsider = sessions
        .issue_token(erin.clone().with_tenant("globex"), LoginOptions::default())
        .await
        .err();
    assert!(
        matches!(outsider, Some(AuthError::Unauthorized)),
        "{outsider:?}"
    );
    sessions
        .issue_token(erin, LoginOptions::default())
        .await
        .unwrap();

    let step = factors
        .login("dave", password(PASSWORD), Some("acme"))
        .await;
    let Ok(LoginStep::Challenge(challenge)) = step else {
        panic!("an account with TOTP gets a challenge");
    };
    let named = app.two_factor_login_of(guard).unwrap();
    assert!(named.open(&challenge).is_ok(), "signed under the guard");
    let now = kxed_core::clock::now().duration_since(UNIX_EPOCH).unwrap();
    let code = secret.code(now.as_secs() as i64 / TOTP_STEP_SECONDS);
    let verified = factors.verify(&challenge, &code).await.unwrap();
    assert_eq!(
        named.open(&challenge).unwrap().security_stamp(),
        verified.security_stamp.as_deref()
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
    let replay = factors.verify(&challenge, &code).await.unwrap_err();
    assert_eq!(replay.code(), Some("invalid_two_factor"));

    admin.set_disabled(ids[1], true).await.unwrap();
    let voided = factors.verify(&challenge, "000000").await.unwrap_err();
    assert_eq!(voided.code(), Some("invalid_login_challenge"));
    running.shutdown().await.unwrap();
}

/// 应用自己构造 service 走 `database` 时不必另外构造或发布什么：句柄按 `with_guard` 的 guard 签发，service 与 Panel 的是同一份。
#[tokio::test]
async fn the_database_entry_serves_json_login_on_the_guard_written_once() {
    let directory = scratch();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.join("fly.sqlite").display()
    );
    let db = Database::connect(url.as_str()).await.unwrap();
    let key = TotpKey::from_hex(TOTP_KEY).unwrap();
    let service = SeaOrmAccountService::new(db.clone(), key, "kxed")
        .await
        .unwrap();
    let accounts = FlyAccounts::new("/account", "/t/{tenant}/admin", service).unwrap();
    let accounts = Arc::new(accounts.with_guard("admin").unwrap());
    let app_key = format!("{}AQ==", "AQEB".repeat(21));
    let migrate =
        SeaOrmPlugin::from_connection(db).migrate::<Migrator>(MigrationLock::new("fly.tests"));
    let mut running = PluginHarness::new()
        .config_override("app.key", app_key.as_str())
        .config_override("database.url", url.as_str())
        .plugin(migrate)
        .plugin(FlyAccountPlugin::database(accounts.clone()))
        .boot()
        .await
        .unwrap();
    let app = running.app();
    same_service(app, &accounts);
    let factors = app.fly_two_factor().unwrap();
    assert_eq!(factors.guard().as_str(), "admin");
    assert!(Arc::ptr_eq(
        &factors.auth_sessions(),
        &app.auth_sessions_of("admin").unwrap()
    ));
    let account = NewAccount {
        username: "frank",
        display_name: "Frank",
        password: PASSWORD,
    };
    accounts
        .admin()
        .unwrap()
        .create_user(account)
        .await
        .unwrap();
    let step = factors.login("frank", password(PASSWORD), None).await;
    let Ok(LoginStep::Authenticated(frank)) = step else {
        panic!("an account without TOTP signs in at the password step");
    };
    let issued = factors
        .auth_sessions()
        .issue_token(frank, LoginOptions::default())
        .await
        .unwrap();
    let identity = factors
        .auth_sessions()
        .authenticate_token(issued.token.expose_secret())
        .await
        .unwrap();
    assert_eq!(identity.guard().as_str(), "admin");
    running.shutdown().await.unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}

/// 应用自己实现的 `AccountService` 同样走 JSON 两步登录：密码一步与第二步都经它的 `login` 与 `challenge`，签发时按它核对安全戳。
#[tokio::test]
async fn json_login_runs_on_an_application_account_service() {
    let directory = Arc::new(Directory::default());
    let accounts = FlyAccounts::new("/account", "/admin", directory.clone()).unwrap();
    let app_key = format!("{}AQ==", "AQEB".repeat(21));
    let mut running = PluginHarness::new()
        .config_override("app.key", app_key.as_str())
        .config_override("audit.actor_id_type", "varchar")
        .config_override("database.url", "sqlite::memory:")
        .plugin(SeaOrmPlugin::new())
        .plugin(FlyAccountPlugin::database(Arc::new(accounts)))
        .boot()
        .await
        .unwrap();
    let factors = running.app().fly_two_factor().unwrap();
    let refused = factors
        .login("alice", password("not-the-password"), None)
        .await
        .expect_err("a wrong password is refused");
    assert_eq!(refused.code(), Some("invalid_credentials"));

    directory.require_totp();
    let step = factors
        .login("alice", password("correct-password"), None)
        .await;
    let Ok(LoginStep::Challenge(challenge)) = step else {
        panic!("an account with TOTP gets a challenge");
    };
    let wrong = factors.verify(&challenge, "000000").await.unwrap_err();
    assert_eq!(wrong.code(), Some("invalid_two_factor"));
    let verified = factors.verify(&challenge, "recovery-code").await.unwrap();
    assert_eq!(verified.subject, "alice");
    let issued = factors
        .auth_sessions()
        .issue_token(verified, LoginOptions::default())
        .await
        .unwrap();
    let identity = factors
        .auth_sessions()
        .authenticate_token(issued.token.expose_secret())
        .await
        .unwrap();
    assert_eq!(identity.subject(), "alice");
    running.shutdown().await.unwrap();
}
