//! `AuthPlugin::with_accounts()` 账户表契约测试：覆盖启动建表、注册、登录、改密、停用、两步验证持久化与运维命令，在 SQLite 及 `KXED_TEST_AUTH_DATABASE_URL` 指向的 PostgreSQL、MySQL、TiDB 上运行同一套断言。

#[cfg(feature = "auth-sqlite")]
mod audit_log;
mod commands;
mod confirm;
mod delete;
mod login;
mod migration;
mod preflight;
mod prompted;
mod rekey;
#[cfg(feature = "auth-sqlite")]
mod source;
#[cfg(all(feature = "auth-sqlite", feature = "auth-session"))]
mod totp_transaction;
mod two_factor;
mod within;

#[cfg(feature = "auth-sqlite")]
use crate::auth::LOGIN_QUOTA;
use crate::auth::{AppCtxAuth, AuthPlugin, AuthSessions, LoginOptions, LoginStep, SeaOrmAccounts};
use crate::seaorm::SeaOrmPlugin;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use kxed_core::crypto::MIN_APP_KEY_BYTES;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{AppErr, ExposeSecret, SecretString};
use sea_orm::{ConnectionTrait, DatabaseConnection};
use std::time::{SystemTime, UNIX_EPOCH};

const KEY: u8 = 7;

fn harness(url: &str) -> PluginHarness {
    keyed(url, KEY, &[])
}

/// `app.key` 取 `current` 填满的字节，`app.previous_keys` 依次取 `previous` 里的字节。
fn keyed(url: &str, current: u8, previous: &[u8]) -> PluginHarness {
    let previous: Vec<String> = previous
        .iter()
        .map(|byte| {
            STANDARD.encode(std::array::from_fn::<u8, MIN_APP_KEY_BYTES, _>(|i| {
                byte.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8)
            }))
        })
        .collect();
    PluginHarness::new()
        .config_override("database.url", url)
        .config_override(
            "app.key",
            STANDARD.encode(std::array::from_fn::<u8, MIN_APP_KEY_BYTES, _>(|i| {
                current.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8)
            })),
        )
        .config_override("app.previous_keys", previous)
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

/// 账户表签出的 subject 就是账户 id 的十进制写法。
fn account_id(subject: &str) -> i64 {
    subject.parse().unwrap()
}

fn accounts(running: &RunningPluginHarness) -> SeaOrmAccounts {
    running.app().accounts().unwrap()
}

/// 各段放入 `Box::pin` 以避免 debug 构建下子 Future 栈帧叠加（尤其叠加 MySQL TLS 握手时）超出测试线程 2 MiB 栈上限。
async fn contract(url: &str) {
    let mut running = Box::pin(harness(url).boot()).await.unwrap();
    let database = running.require_state::<DatabaseConnection>().unwrap();
    // 账户表每轮重建、id 从 1 重来，前几轮留在 `user` 命名空间的会话会计入同一 subject 的会话上限。
    for table in ["kxed_auth_records", "kxed_auth_subjects"] {
        let delete = format!("DELETE FROM {table} WHERE namespace = 'user'");
        database.execute_unprepared(&delete).await.unwrap();
    }
    let alice = unique("alice");
    let changed = Box::pin(basics(&running, &alice)).await;
    let accounts = accounts(&running);
    Box::pin(two_factor::contract(&accounts, &database, &alice, changed)).await;
    Box::pin(login::contract(&running, &database)).await;
    Box::pin(commands::contract(&running, url)).await;
    Box::pin(confirm::contract(&running)).await;
    Box::pin(delete::contract(&running, &database)).await;
    Box::pin(prompted::contract(&running)).await;
    crate::auth::accounts::drop_tables(&database).await.unwrap();
    running.shutdown().await.unwrap();
    Box::pin(rekey::contract(url)).await;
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
        (422, "invalid_username".to_owned())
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
    let LoginStep::Authenticated(signed) = accounts.login(alice, password()).await.unwrap() else {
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
    let id = account_id(&subject);
    let renewed = accounts
        .set_password(id, changed.clone())
        .await
        .unwrap()
        .expect("the account exists");
    assert!(
        auth.authenticate_token(&token).await.is_err(),
        "a new stamp revokes old tokens"
    );
    assert_eq!(
        refused(accounts.login(alice, password()).await),
        (401, "invalid_credentials".to_owned())
    );
    if let Err(error) = accounts.login(alice, changed.clone()).await {
        panic!("the changed password logs in: {error:?}");
    }
    let token = auth
        .issue_token(renewed, LoginOptions::default())
        .await
        .unwrap();
    let token = token.token.expose_secret().to_owned();
    if let Err(error) = auth.authenticate_token(&token).await {
        panic!("the token issued after the change authenticates: {error:?}");
    }

    assert!(accounts.set_disabled(id, true).await.unwrap());
    assert!(
        auth.authenticate_token(&token).await.is_err(),
        "disabling revokes the account's tokens"
    );
    assert_eq!(
        refused(accounts.login(alice, changed.clone()).await),
        (401, "invalid_credentials".to_owned())
    );
    assert!(accounts.set_disabled(id, false).await.unwrap());
    // 按账户 id 操作的方法遇到不存在的账户一律不报错，与当前登录者入口的 401 分开。
    let missing = i64::MAX;
    assert!(!accounts.set_disabled(missing, true).await.unwrap());
    let unchanged = accounts.set_password(missing, changed.clone()).await;
    assert!(unchanged.unwrap().is_none());
    assert!(accounts.find_by_id(missing).await.unwrap().is_none());
    changed
}

#[cfg(feature = "auth-sqlite")]
#[tokio::test]
async fn sqlite_accounts_register_sign_in_and_keep_two_factor_secrets() {
    let path = std::env::temp_dir().join(format!("kxed-{}.sqlite", unique("accounts")));
    contract(&format!("sqlite://{}?mode=rwc", path.display())).await;
    std::fs::remove_file(path).unwrap();
}

/// 进程内计数表满时，需要新键的登录 503 `rate_limit_unavailable`，不在不计数的情况下放行；不存在的用户名只占来源的键，已在表里的来源照常登录。
#[cfg(feature = "auth-sqlite")]
#[tokio::test]
async fn sqlite_a_full_login_table_refuses_new_sources() {
    use crate::security::RateLimitError;
    let path = std::env::temp_dir().join(format!("kxed-{}.sqlite", unique("full")));
    let url = format!("sqlite://{}?mode=rwc", path.display());
    let mut running = harness(&url).boot().await.unwrap();
    let gina = unique("gina");
    let known = login::from(&running, "192.0.2.10");
    known.register(&gina, password()).await.unwrap();
    assert_eq!(
        refused(known.login(&gina, login::wrong()).await),
        (401, "invalid_credentials".to_owned())
    );
    let limiter = running
        .require_state::<crate::auth::ctx::ProcessTwoFactor>()
        .unwrap()
        .0
        .clone();
    let mut filled = 0_u32;
    loop {
        let key = format!("fill|{filled}");
        match limiter.hit(&LOGIN_QUOTA, &key, LOGIN_QUOTA.burst()).await {
            Ok(_) => filled += 1,
            Err(RateLimitError::Unavailable) => break,
            Err(error) => panic!("{error}"),
        }
        assert!(filled < 1 << 20, "the process-local table is bounded");
    }
    let stranger = login::from(&running, "192.0.2.11");
    assert_eq!(
        refused(stranger.login(&gina, password()).await),
        (503, "rate_limit_unavailable".to_owned())
    );
    assert_eq!(
        refused(stranger.login(&unique("nobody"), password()).await),
        (401, "invalid_credentials".to_owned())
    );
    if let Err(error) = known.login(&gina, password()).await {
        panic!("a known account logs in: {error:?}");
    }
    running.shutdown().await.unwrap();
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
#[ignore = "requires KXED_TEST_AUTH_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn shared_database_accounts_contract() {
    let url =
        std::env::var("KXED_TEST_AUTH_DATABASE_URL").expect("set KXED_TEST_AUTH_DATABASE_URL");
    if let Ok(user) = std::env::var(commands::PASSWORD_CHILD) {
        return commands::run_child(&url, "password", &user).await;
    }
    if let Ok(user) = std::env::var(commands::CREATE_CHILD) {
        return commands::run_child(&url, "create", &user).await;
    }
    Box::pin(migration::migrate_skips_ddl_while_a_writer_holds_the_table(
        &url,
    ))
    .await;
    Box::pin(migration::blocked_migration_fails_closed(&url)).await;
    Box::pin(migration::migrate_converts_a_non_binary_username_column(
        &url,
    ))
    .await;
    Box::pin(contract(&url)).await;
    Box::pin(within::another_database_of_the_same_server(&url)).await;
}
