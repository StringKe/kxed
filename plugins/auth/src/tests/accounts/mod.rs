//! `AuthPlugin::with_accounts()` 的账户表：经 `SeaOrmPlugin` 启动、注册、登录、改密、停用、第二因素持久化与运维命令。
//! 同一份合同在 SQLite 与 `KXED_AUTH_TEST_DATABASE_URL` 指向的 PostgreSQL、MySQL、TiDB 上运行。

mod commands;
mod delete;
mod login;
mod preflight;
mod rekey;
mod second_factor;

use crate::{
    AccountLogin, AppCtxAuth, AuthPlugin, AuthSessions, LoginOptions, SeaOrmAccounts, LOGIN_QUOTA,
};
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
    keyed(url, KEY, &[])
}

/// `app.key` 取 `current` 填满的字节，`app.previous_keys` 依次取 `previous` 里的字节。
fn keyed(url: &str, current: u8, previous: &[u8]) -> PluginHarness {
    let previous: Vec<String> = previous
        .iter()
        .map(|byte| STANDARD.encode([*byte; MIN_APP_KEY_BYTES]))
        .collect();
    PluginHarness::new()
        .config_override("database.url", url)
        .config_override("app.key", STANDARD.encode([current; MIN_APP_KEY_BYTES]))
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
    commands::contract(&running, url).await;
    delete::contract(&running, &database).await;
    crate::accounts::drop_tables(&database).await.unwrap();
    running.shutdown().await.unwrap();
    rekey::contract(url).await;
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

/// 进程内计数表满时，需要新键的登录 503 `rate_limit_unavailable`，不在不计数的情况下放行；不存在的用户名只占来源的键，已在表里的来源照常登录。
#[cfg(feature = "storage-sqlite")]
#[tokio::test]
async fn sqlite_a_full_login_table_refuses_new_sources() {
    use kxed_plugin_security::RateLimitError;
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
        .require_state::<crate::ctx::ProcessSecondFactors>()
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
    assert!(known.login(&gina, password()).await.is_ok());
    running.shutdown().await.unwrap();
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
#[ignore = "requires KXED_AUTH_TEST_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn shared_database_accounts_contract() {
    let url =
        std::env::var("KXED_AUTH_TEST_DATABASE_URL").expect("set KXED_AUTH_TEST_DATABASE_URL");
    if let Ok(user) = std::env::var(commands::PASSWORD_CHILD) {
        return commands::run_child(&url, "password", &user).await;
    }
    if let Ok(user) = std::env::var(commands::CREATE_CHILD) {
        return commands::run_child(&url, "create", &user).await;
    }
    migrate_skips_ddl_while_a_writer_holds_the_table(&url).await;
    blocked_migration_fails_closed(&url).await;
    migrate_converts_a_non_binary_username_column(&url).await;
    contract(&url).await;
}

/// MySQL 上排序规则不对的旧账户表由 migrate 就地转成 `utf8mb4_bin`，随后 contract 里只差重音的两个用户名各自注册成功；
/// 写事务持表时转换在 `lock_wait_timeout` 后失败而不是排队。PostgreSQL 与 SQLite 没有可选的排序规则；
/// TiDB 的非二进制排序规则依赖集群开关，这一步只在 MySQL 上做。
async fn migrate_converts_a_non_binary_username_column(url: &str) {
    use sea_orm::{ConnectionTrait, DbBackend, Statement, TransactionTrait};
    let database = sea_orm::Database::connect(url).await.unwrap();
    let backend = database.get_database_backend();
    let version = Statement::from_string(backend, "SELECT VERSION()");
    let mysql = backend == DbBackend::MySql
        && !database
            .query_one_raw(version)
            .await
            .unwrap()
            .unwrap()
            .try_get_by_index::<String>(0)
            .unwrap()
            .contains("TiDB");
    if mysql {
        SeaOrmAccounts::migrate(&database).await.unwrap();
        database
            .execute_unprepared(
                "ALTER TABLE kxed_users CONVERT TO CHARACTER SET utf8mb4 COLLATE utf8mb4_0900_ai_ci",
            )
            .await
            .unwrap();
        let writer = database.begin().await.unwrap();
        writer
            .execute_unprepared("UPDATE kxed_users SET username = username WHERE 1 = 0")
            .await
            .unwrap();
        let limit = kxed_core::testing::EVENT_LIMIT;
        let blocked = tokio::time::timeout(limit, SeaOrmAccounts::migrate(&database))
            .await
            .expect("the conversion must not wait for writers indefinitely");
        assert!(blocked.is_err(), "{blocked:?}");
        writer.rollback().await.unwrap();
        SeaOrmAccounts::migrate(&database).await.unwrap();
    }
    if backend == DbBackend::MySql {
        // 建表后锁要立刻空出：留在池里某条连接上时，下一个用到别的连接的进程会等满 5 秒后失败。
        crate::accounts::drop_tables(&database).await.unwrap();
        SeaOrmAccounts::migrate(&database).await.unwrap();
        let free = "SELECT CAST(IS_FREE_LOCK('kxed_accounts_ddl') AS SIGNED)";
        let row = database
            .query_one_raw(Statement::from_string(backend, free))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.try_get_by_index::<i64>(0).unwrap(), 1);
    }
    database.close().await.unwrap();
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

/// PostgreSQL 上缺索引时 migrate 要执行 DDL：写事务持锁时它在 `lock_timeout` 后失败而不是排队，锁释放后再次迁移补齐。
async fn blocked_migration_fails_closed(url: &str) {
    use sea_orm::{ConnectionTrait, DbBackend, Statement, TransactionTrait};
    let database = sea_orm::Database::connect(url).await.unwrap();
    if database.get_database_backend() != DbBackend::Postgres {
        return database.close().await.unwrap();
    }
    SeaOrmAccounts::migrate(&database).await.unwrap();
    let index = |sql: &str| Statement::from_string(DbBackend::Postgres, sql);
    let found = "SELECT indexname FROM pg_indexes WHERE schemaname = current_schema() \
                 AND tablename = 'kxed_user_recovery_codes' AND indexname <> 'kxed_user_recovery_codes_pkey'";
    let name: String = database
        .query_one_raw(index(found))
        .await
        .unwrap()
        .expect("the recovery code table has a secondary index")
        .try_get_by_index(0)
        .unwrap();
    database
        .execute_unprepared(&format!("DROP INDEX \"{name}\""))
        .await
        .unwrap();
    let writer = database.begin().await.unwrap();
    writer
        .execute_unprepared("UPDATE kxed_user_recovery_codes SET code_hash = code_hash WHERE 1 = 0")
        .await
        .unwrap();
    let limit = kxed_core::testing::EVENT_LIMIT;
    let migrated = tokio::time::timeout(limit, SeaOrmAccounts::migrate(&database))
        .await
        .expect("the migration must not wait for writers indefinitely");
    assert!(migrated.is_err(), "{migrated:?}");
    writer.rollback().await.unwrap();
    SeaOrmAccounts::migrate(&database).await.unwrap();
    let restored = format!("SELECT to_regclass('\"{name}\"') IS NOT NULL");
    let row = database.query_one_raw(index(&restored)).await.unwrap();
    assert!(row.unwrap().try_get_by_index::<bool>(0).unwrap());
    database.close().await.unwrap();
}
