//! `FlyAccountPlugin::database` 的依赖、建表、readiness、回滚与停机合同。

use super::service::Directory;
use crate::{FlyAccountPlugin, FlyAccounts};
use kxed_core::access::{AccessFuture, Grants, GuardAccess, GuardAccessRegistry};
use kxed_core::testing::PluginHarness;
use kxed_core::Identity;
use kxed_plugin_auth::{AuthGuard, AuthGuards, AuthPlugin, MemoryAuthStore};
use kxed_plugin_seaorm::sea_orm::{ConnectionTrait, DatabaseConnection};
use kxed_plugin_seaorm::SeaOrmPlugin;
use kxed_plugin_session::{
    SessionPlugin, SessionStoreHandle, SessionStoreLocality, SessionStoreScope,
};
use std::sync::Arc;

fn accounts() -> Arc<FlyAccounts> {
    Arc::new(FlyAccounts::new("/account", "/admin", Arc::new(Directory::default())).unwrap())
}

fn harness(accounts: Arc<FlyAccounts>) -> PluginHarness {
    harness_with(FlyAccountPlugin::database(accounts))
}

fn harness_with(plugin: FlyAccountPlugin) -> PluginHarness {
    PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .plugin(SeaOrmPlugin::new())
        .plugin(plugin)
}

struct NoGrants;

impl GuardAccess for NoGrants {
    fn grants<'a>(&'a self, _: &'a Identity) -> AccessFuture<'a> {
        Box::pin(async { Ok(Grants::default()) })
    }
}

#[tokio::test]
async fn the_database_entry_requires_the_seaorm_plugin() {
    let message = PluginHarness::new()
        .plugin(FlyAccountPlugin::database(accounts()))
        .boot()
        .await
        .err()
        .expect("boot must fail without a database")
        .to_string();
    assert!(message.contains("DatabaseCapability"), "{message}");
}

#[tokio::test]
async fn start_creates_both_tables_and_provides_session_and_auth_state() {
    let mut running = harness(accounts()).boot().await.unwrap();
    assert!(running.readiness().is_ready());
    assert!(running.state::<FlyAccounts>().is_some());
    assert!(running.state::<SessionStoreHandle>().is_some());
    let guards = running.require_state::<AuthGuards>().unwrap();
    let default = guards.default_guard();
    assert!(guards
        .get(default.as_str())
        .is_some_and(|sessions| sessions.supports_sessions()));
    let scope = running.require_state::<SessionStoreScope>().unwrap();
    assert_eq!(scope.locality(), SessionStoreLocality::ProcessLocal);
    let database = running.require_state::<DatabaseConnection>().unwrap();
    for table in [
        "kxed_auth_records",
        "kxed_auth_subjects",
        "kxed_session_records",
    ] {
        database
            .execute_unprepared(&format!("SELECT COUNT(*) FROM {table}"))
            .await
            .unwrap_or_else(|error| panic!("{table} was not created: {error}"));
    }
    running.shutdown().await.unwrap();
    assert!(running.is_shutdown());
}

#[tokio::test]
async fn a_failure_after_the_stores_started_rolls_back_and_the_accounts_boot_again() {
    let accounts = accounts();
    let message = harness(accounts.clone())
        .config_override("fly.accounts.max_credential_bytes", 4096)
        .boot()
        .await
        .err()
        .expect("an invalid account section must fail start")
        .to_string();
    assert!(message.contains("max_credential_bytes"), "{message}");
    for _ in 0..2 {
        let mut running = harness(accounts.clone()).boot().await.unwrap();
        assert!(running.state::<FlyAccounts>().is_some());
        running.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn a_configured_session_backend_fails_closed_before_any_table_is_created() {
    let message = harness(accounts())
        .config_override("session.backend", "memory")
        .boot()
        .await
        .err()
        .expect("session.backend must stay auto")
        .to_string();
    assert!(message.contains("session.backend"), "{message}");
}

/// 账户 guard 是默认 guard 或具名 guard 时，`with_access` 都挂到 Fly 账户登录的那个 guard 上，与 builder 调用顺序无关。
#[tokio::test]
async fn with_access_attaches_to_the_guard_the_accounts_sign_into() {
    let named = || {
        let directory = Arc::new(Directory::default());
        let accounts = FlyAccounts::new("/account", "/admin", directory).unwrap();
        Arc::new(accounts.with_guard("admin").unwrap())
    };
    let cases = [
        (
            FlyAccountPlugin::database(accounts()).with_access(Arc::new(NoGrants)),
            "user",
        ),
        (
            FlyAccountPlugin::database(named()).with_access(Arc::new(NoGrants)),
            "admin",
        ),
        (
            FlyAccountPlugin::database(named())
                .guard(AuthGuard::new("api").unwrap())
                .with_access(Arc::new(NoGrants)),
            "admin",
        ),
    ];
    for (plugin, guard) in cases {
        let mut running = harness_with(plugin).boot().await.unwrap();
        let access = running.require_state::<GuardAccessRegistry>().unwrap();
        assert!(access.contains(guard), "{guard}");
        running.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn an_extra_guard_lets_auth_jwt_guard_name_an_api_guard() {
    let undeclared = harness(accounts())
        .config_override("auth.jwt.guard", "api")
        .boot()
        .await
        .err()
        .expect("an undeclared JWT guard must fail")
        .to_string();
    assert!(
        undeclared.contains("configured but not declared"),
        "{undeclared}"
    );
    let plugin = FlyAccountPlugin::database(accounts()).guard(AuthGuard::new("api").unwrap());
    let mut running = harness_with(plugin)
        .config_override("auth.jwt.guard", "api")
        .boot()
        .await
        .unwrap();
    let guards = running.require_state::<AuthGuards>().unwrap();
    assert!(guards.is_declared("api"));
    assert!(guards
        .get("user")
        .is_some_and(|sessions| sessions.supports_sessions()));
    running.shutdown().await.unwrap();
}

/// `new` 不内含 `AuthPlugin`，builder 不能静默丢掉，报错指向应用自己注册的 `AuthPlugin`。
#[tokio::test]
async fn the_auth_builders_on_the_plain_entry_fail_closed() {
    let accounts = accounts();
    let store = Arc::new(MemoryAuthStore::new(16).unwrap());
    let message = PluginHarness::new()
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(store, accounts.clone())
                .with_sessions(),
        )
        .plugin(FlyAccountPlugin::new(accounts).with_access(Arc::new(NoGrants)))
        .boot()
        .await
        .err()
        .expect("with_access on FlyAccountPlugin::new must fail")
        .to_string();
    assert!(
        message.contains("call with_access on the AuthPlugin you register"),
        "{message}"
    );
}
