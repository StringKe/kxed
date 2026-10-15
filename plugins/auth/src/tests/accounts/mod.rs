//! `AuthPlugin::with_accounts()` 的账户表：经 `SeaOrmPlugin` 启动、注册、登录、改密、停用、第二因素持久化与运维命令。
//! 同一份合同在 SQLite 与 `KXED_AUTH_TEST_DATABASE_URL` 指向的 PostgreSQL、MySQL、TiDB 上运行。

mod commands;
mod login;
mod preflight;
mod second_factor;

use crate::{AccountLogin, AppCtxAuth, AuthPlugin, AuthSessions, LoginOptions, SeaOrmAccounts};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use kxed_core::crypto::MIN_APP_KEY_BYTES;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{AppErr, ExposeSecret, SecretString};
use kxed_plugin_seaorm::SeaOrmPlugin;
use sea_orm::DatabaseConnection;
use std::time::{SystemTime, UNIX_EPOCH};

const KEY: u8 = 7;

fn harness(url: &str) -> PluginHarness {
    PluginHarness::new()
        .config_override("database.url", url)
        .config_override("app.key", STANDARD.encode([KEY; MIN_APP_KEY_BYTES]))
        .config_override("auth.password.hash_memory_kib", 8)
        .config_override("auth.password.hash_iterations", 1)
        .config_override("auth.password.hash_parallelism", 1)
        .plugin(SeaOrmPlugin::new())
        .plugin(AuthPlugin::new().with_accounts())
}

/// 共享测试库上多次运行互不冲突；全小写，与账户表存储的规整形式相同。
fn unique(label: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{label}-{}-{nanos}", std::process::id())
}

fn refused<T>(result: Result<T, AppErr>) -> (u16, String) {
    let error = result.err().expect("the call must be refused");
    (
        error.status().as_u16(),
        error.code().unwrap_or_default().to_owned(),
    )
}

fn password() -> SecretString {
    SecretString::from("correct horse battery")
}

fn accounts(running: &RunningPluginHarness) -> SeaOrmAccounts {
    running.app().accounts().unwrap()
}

async fn contract(url: &str) {
    let mut running = harness(url).boot().await.unwrap();
    let alice = unique("alice");
    let changed = basics(&running, &alice).await;
    let database = running.require_state::<DatabaseConnection>().unwrap();
    second_factor::contract(&accounts(&running), &database, &alice, changed).await;
    login::contract(&running, &database).await;
    commands::contract(&running).await;
    crate::accounts::drop_tables(&database).await.unwrap();
    running.shutdown().await.unwrap();
}

/// 注册、登录、改密与停用；返回改过的密码。
async fn basics(running: &RunningPluginHarness, alice: &str) -> SecretString {
    let accounts = accounts(running);
    let auth = running.require_state::<AuthSessions>().unwrap();
    let created = accounts
        .register(&format!("  {alice} "), password())
        .await
        .unwrap();
    let subject = created.subject.clone();
    assert_eq!(
        refused(accounts.register(alice, password()).await),
        (409, "username_taken".to_owned())
    );
    assert_eq!(
        refused(accounts.register(" ", password()).await),
        (422, "username_invalid".to_owned())
    );
    let short = SecretString::from("eleven char");
    assert_eq!(
        refused(accounts.register(&unique("bob"), short).await),
        (422, "password_too_short".to_owned())
    );
    for (name, secret) in [
        (alice, "wrong horse"),
        ("nobody-here", "correct horse battery"),
    ] {
        let result = accounts.login(name, SecretString::from(secret)).await;
        assert_eq!(refused(result), (401, "invalid_credentials".to_owned()));
    }
    let AccountLogin::Authenticated(signed) = accounts.login(alice, password()).await.unwrap()
    else {
        panic!("an account without TOTP signs in with the password alone");
    };
    assert_eq!(signed.subject, subject);
    let issued = auth
        .issue_token(signed, LoginOptions::default())
        .await
        .unwrap();
    let token = issued.token.expose_secret().to_owned();
    assert_eq!(
        auth.authenticate_token(&token).await.unwrap().subject(),
        subject
    );

    let changed = SecretString::from("battery staple horse");
    let renewed = accounts
        .change_password(&subject, changed.clone())
        .await
        .unwrap();
    assert!(
        auth.authenticate_token(&token).await.is_err(),
        "a new stamp revokes old tokens"
    );
    assert_eq!(
        refused(accounts.login(alice, password()).await),
        (401, "invalid_credentials".to_owned())
    );
    assert!(accounts.login(alice, changed.clone()).await.is_ok());
    let token = auth
        .issue_token(renewed, LoginOptions::default())
        .await
        .unwrap();
    let token = token.token.expose_secret().to_owned();
    assert!(auth.authenticate_token(&token).await.is_ok());

    assert!(accounts.set_disabled(&subject, true).await.unwrap());
    assert!(
        auth.authenticate_token(&token).await.is_err(),
        "disabling revokes the account's tokens"
    );
    assert_eq!(
        refused(accounts.login(alice, changed.clone()).await),
        (401, "invalid_credentials".to_owned())
    );
    assert!(accounts.set_disabled(&subject, false).await.unwrap());
    assert!(!accounts.set_disabled("not-an-id", true).await.unwrap());
    changed
}

#[cfg(feature = "storage-sqlite")]
#[tokio::test]
async fn sqlite_accounts_register_sign_in_and_keep_second_factors() {
    let path = std::env::temp_dir().join(format!("kxed-{}.sqlite", unique("accounts")));
    contract(&format!("sqlite://{}?mode=rwc", path.display())).await;
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
#[ignore = "requires KXED_AUTH_TEST_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn shared_database_accounts_contract() {
    let url =
        std::env::var("KXED_AUTH_TEST_DATABASE_URL").expect("set KXED_AUTH_TEST_DATABASE_URL");
    migrate_skips_ddl_while_a_writer_holds_the_table(&url).await;
    contract(&url).await;
}

/// 结构完整时 migrate 只读目录，写事务持锁期间启动不排队；与 `contract` 串行，避免它收尾删表时并发。
async fn migrate_skips_ddl_while_a_writer_holds_the_table(url: &str) {
    use sea_orm::{ConnectionTrait, TransactionTrait};
    let database = sea_orm::Database::connect(url).await.unwrap();
    SeaOrmAccounts::migrate(&database).await.unwrap();
    let writer = database.begin().await.unwrap();
    writer
        .execute_unprepared("UPDATE kxed_user_recovery_codes SET code_hash = code_hash WHERE 1 = 0")
        .await
        .unwrap();
    let limit = kxed_core::testing::EVENT_LIMIT;
    let migrated = tokio::time::timeout(limit, SeaOrmAccounts::migrate(&database)).await;
    assert!(matches!(migrated, Ok(Ok(()))), "{migrated:?}");
    writer.rollback().await.unwrap();
    database.close().await.unwrap();
}
