//! `AuthPlugin::with_accounts()` 的账户表：经 `SeaOrmPlugin` 启动、注册、登录、改密、停用与第二因素持久化。

use crate::{
    hash_recovery_code, recovery_codes, users, AccountLogin, AuthError, AuthPlugin, AuthSessions,
    LoginOptions, PasswordVerifier, SeaOrmAccounts, SecondFactorAccounts, TotpAccounts, TotpSecret,
    TwoFactorLogin,
};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use kxed_core::crypto::{AppKey, Signer, MIN_APP_KEY_BYTES};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppErr, ExposeSecret, GuardName, SecretString};
use kxed_plugin_seaorm::SeaOrmPlugin;
use kxed_plugin_security::RateLimiter;
use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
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

/// 共享测试库上多次运行互不冲突。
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

async fn contract(url: &str) {
    let mut running = harness(url).boot().await.unwrap();
    let accounts = running.require_state::<SeaOrmAccounts>().unwrap();
    let passwords = running.require_state::<PasswordVerifier>().unwrap();
    let auth = running.require_state::<AuthSessions>().unwrap();
    let alice = unique("alice");
    let created = accounts
        .register(&passwords, &format!("  {alice} "), password())
        .await
        .unwrap();
    let subject = created.subject.clone();
    assert_eq!(
        refused(accounts.register(&passwords, &alice, password()).await),
        (409, "username_taken".to_owned())
    );
    assert_eq!(
        refused(accounts.register(&passwords, " ", password()).await),
        (422, "username_invalid".to_owned())
    );
    let short = SecretString::from("short");
    assert_eq!(
        refused(accounts.register(&passwords, &unique("bob"), short).await),
        (422, "password_too_short".to_owned())
    );
    for (name, secret) in [
        (alice.as_str(), "wrong horse"),
        ("nobody-here", "correct horse battery"),
    ] {
        let result = accounts
            .login(&passwords, name, SecretString::from(secret))
            .await;
        assert_eq!(refused(result), (401, "invalid_credentials".to_owned()));
    }
    let AccountLogin::Authenticated(signed) = accounts
        .login(&passwords, &alice, password())
        .await
        .unwrap()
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
        .change_password(&passwords, &subject, changed.clone())
        .await
        .unwrap();
    assert!(
        auth.authenticate_token(&token).await.is_err(),
        "a new stamp revokes old tokens"
    );
    assert_eq!(
        refused(accounts.login(&passwords, &alice, password()).await),
        (401, "invalid_credentials".to_owned())
    );
    assert!(accounts
        .login(&passwords, &alice, changed.clone())
        .await
        .is_ok());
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
    assert_eq!(accounts.security_stamp(&subject).await.unwrap(), None);
    assert_eq!(
        refused(accounts.login(&passwords, &alice, changed.clone()).await),
        (401, "invalid_credentials".to_owned())
    );
    assert!(accounts.set_disabled(&subject, false).await.unwrap());
    assert!(!accounts.set_disabled("not-an-id", true).await.unwrap());

    let database = running.require_state::<DatabaseConnection>().unwrap();
    second_factor(&accounts, &passwords, &database, &alice, changed).await;
    crate::accounts::drop_tables(&database).await.unwrap();
    running.shutdown().await.unwrap();
}

async fn second_factor(
    accounts: &SeaOrmAccounts,
    passwords: &PasswordVerifier,
    database: &DatabaseConnection,
    alice: &str,
    password: SecretString,
) {
    let found = users::Entity::find()
        .filter(users::Column::Username.eq(alice))
        .one(database)
        .await
        .unwrap()
        .unwrap();
    let subject = found.id.to_string();
    let secret = TotpSecret::generate().unwrap();
    let codes = recovery_codes(2).unwrap();
    fn hashes(codes: &[String]) -> Vec<String> {
        codes
            .iter()
            .map(|code| hash_recovery_code(code).unwrap().unwrap())
            .collect()
    }
    assert!(accounts.totp(&subject).await.unwrap().is_none());
    assert!(!accounts
        .consume_recovery_code(&subject, &codes[0])
        .await
        .unwrap());
    assert!(!accounts
        .replace_recovery_codes(&subject, hashes(&codes))
        .await
        .unwrap());
    assert!(
        !accounts.advance_totp(&subject, 1).await.unwrap(),
        "no step advances without TOTP"
    );

    let (first, second) = tokio::join!(
        accounts.enable_totp(&subject, &secret, 100, hashes(&codes)),
        accounts.enable_totp(&subject, &secret, 100, hashes(&codes)),
    );
    assert!(
        first.unwrap() ^ second.unwrap(),
        "concurrent confirmations enable once"
    );
    let stored = accounts.totp(&subject).await.unwrap().unwrap();
    assert_eq!(stored.secret.as_bytes(), secret.as_bytes());
    assert_eq!(stored.last_step, Some(100));
    assert!(!accounts.advance_totp(&subject, 100).await.unwrap());
    assert!(accounts.advance_totp(&subject, 101).await.unwrap());
    assert!(
        !accounts.advance_totp(&subject, 101).await.unwrap(),
        "a step is used once"
    );
    let AccountLogin::TwoFactor(pending) = accounts
        .login(passwords, alice, password.clone())
        .await
        .unwrap()
    else {
        panic!("an account with TOTP gets a challenge");
    };

    let login = TwoFactorLogin::new(
        Signer::new(AppKey::from_bytes(&[KEY; MIN_APP_KEY_BYTES]).unwrap()),
        &GuardName::new("user").unwrap(),
        RateLimiter::process_local(),
    );
    let challenge = login.challenge(&pending).unwrap();
    let principal = login
        .open(&challenge)
        .unwrap()
        .verify(accounts, &codes[0])
        .await
        .unwrap();
    assert_eq!(principal.subject, subject);
    let (again, other) = tokio::join!(
        accounts.consume_recovery_code(&subject, &codes[0]),
        accounts.consume_recovery_code(&subject, &codes[1]),
    );
    assert!(!again.unwrap(), "a used recovery code is gone");
    assert!(other.unwrap());
    assert!(!accounts
        .consume_recovery_code(&subject, &codes[1])
        .await
        .unwrap());
    let fresh = recovery_codes(1).unwrap();
    assert!(accounts
        .replace_recovery_codes(&subject, hashes(&fresh))
        .await
        .unwrap());
    assert!(accounts
        .consume_recovery_code(&subject, &fresh[0])
        .await
        .unwrap());

    moved_secret(accounts, passwords, database, &subject).await;
    accounts.disable_totp(&subject).await.unwrap();
    assert!(accounts.totp(&subject).await.unwrap().is_none());
    assert!(!accounts.advance_totp(&subject, 200).await.unwrap());
    assert!(matches!(
        accounts.login(passwords, alice, password).await.unwrap(),
        AccountLogin::Authenticated(_)
    ));
}

/// 密文与账户 id 绑定：复制到另一个账户行后读不出来，按存储损坏返回 503，不会让另一个账户用上它。
async fn moved_secret(
    accounts: &SeaOrmAccounts,
    passwords: &PasswordVerifier,
    database: &DatabaseConnection,
    subject: &str,
) {
    let sealed = accounts.find(subject).await.unwrap().unwrap().totp_secret;
    let other = accounts
        .register(passwords, &unique("mallory"), password())
        .await
        .unwrap();
    users::Entity::update_many()
        .col_expr(users::Column::TotpSecret, Expr::val(sealed))
        .filter(users::Column::Id.eq(other.subject.parse::<i64>().unwrap()))
        .exec(database)
        .await
        .unwrap();
    assert_eq!(
        accounts.totp(&other.subject).await.err(),
        Some(AuthError::Unavailable)
    );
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
    contract(&url).await;
}

/// 缺 `SeaOrmPlugin` 时与 `with_database` 报同一条错误，`config check` 预检与启动结论相同。
#[tokio::test]
async fn with_accounts_without_seaorm_names_the_facade_features() {
    use kxed_core::plugin::{Plugin, ProcessLocalProbe};
    let probe = ProcessLocalProbe::new(
        kxed_core::ConfigLoader::testing().load().unwrap(),
        Vec::new(),
    );
    let checked = AuthPlugin::new()
        .with_accounts()
        .check_config(&probe)
        .expect_err("the check must fail without SeaOrmPlugin")
        .to_string();
    let started = PluginHarness::new()
        .plugin(AuthPlugin::new().with_accounts())
        .boot()
        .await
        .err()
        .expect("boot must fail without SeaOrmPlugin");
    assert!(started.is_configuration(), "{started}");
    let started = started.to_string();
    assert!(
        checked.contains("AuthPlugin::with_database requires SeaOrmPlugin"),
        "{checked}"
    );
    assert!(started.contains(&checked), "{started}\n{checked}");
}
