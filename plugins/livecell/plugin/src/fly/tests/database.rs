//! `FlyAccountPlugin::database` 的依赖、建表、readiness、回滚与停机合同。

use super::service::Directory;
use crate::{FlyAccountPlugin, FlyAccounts};
use kxed_core::testing::PluginHarness;
use kxed_plugin_auth::AuthGuards;
use kxed_plugin_seaorm::sea_orm::{ConnectionTrait, DatabaseConnection};
use kxed_plugin_seaorm::SeaOrmPlugin;
use kxed_plugin_session::{SessionStoreHandle, SessionStoreLocality, SessionStoreScope};
use std::sync::Arc;

fn accounts() -> Arc<FlyAccounts> {
    Arc::new(FlyAccounts::new("/account", "/admin", Arc::new(Directory::default())).unwrap())
}

fn harness(accounts: Arc<FlyAccounts>) -> PluginHarness {
    PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .plugin(SeaOrmPlugin::new())
        .plugin(FlyAccountPlugin::database(accounts))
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
