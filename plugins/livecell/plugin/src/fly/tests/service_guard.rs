//! 应用自己构造账户 service 时 guard 只在 `FlyAccounts::with_guard` 写一次：start 把它交给 service，
//! 按 viewer 读写账户的方法随之不认别的 guard；service 已绑定别的 guard 时 start 报配置错误。

use super::commands::scratch;
use super::seaorm::{Migrator, PASSWORD, TOTP_KEY};
use crate::{FlyAccountPlugin, FlyAccounts};
use kxed_core::testing::PluginHarness;
use kxed_livecell::Viewer;
use kxed_livecell_fly::account::{AccountError, AccountService, NewAccount};
use kxed_livecell_fly::seaorm::account::TotpKey;
use kxed_livecell_fly::seaorm::SeaOrmAccountService;
use kxed_plugin_seaorm::sea_orm::Database;
use kxed_plugin_seaorm::{MigrationLock, SeaOrmPlugin};
use std::path::Path;
use std::sync::Arc;

async fn service(directory: &Path) -> (SeaOrmAccountService, String) {
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.join("fly.sqlite").display()
    );
    let db = Database::connect(url.as_str()).await.unwrap();
    let key = TotpKey::from_hex(TOTP_KEY).unwrap();
    let service = SeaOrmAccountService::new(db, key, "kxed").await.unwrap();
    (service, url)
}

fn harness(url: &str, accounts: Arc<FlyAccounts>) -> PluginHarness {
    let app_key = format!("{}AQ==", "AQEB".repeat(21));
    let migrate = SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("fly.tests"));
    PluginHarness::new()
        .config_override("app.key", app_key.as_str())
        .config_override("database.url", url)
        .plugin(migrate)
        .plugin(FlyAccountPlugin::database(accounts))
}

#[tokio::test]
async fn start_hands_the_account_guard_to_a_service_the_application_built() {
    let directory = scratch();
    let (service, url) = service(&directory).await;
    let accounts = FlyAccounts::new("/account", "/t/{tenant}/admin", service).unwrap();
    let accounts = Arc::new(accounts.with_guard("admin").unwrap());
    let mut running = harness(&url, accounts.clone()).boot().await.unwrap();
    let account = NewAccount {
        username: "grace",
        display_name: "Grace",
        password: PASSWORD,
    };
    let id = accounts.admin().unwrap().create_user(account).await;
    let subject = id.unwrap().to_string();
    let service = accounts.service().unwrap();
    let own = Viewer::authenticated(subject.clone()).with_guard("admin");
    assert_eq!(service.profile(&own).await.unwrap().username, "grace");
    // 另一套用户体系里同一个数字是另一个人，service 不认它。
    let stranger = Viewer::authenticated(subject).with_guard("user");
    let refused = service.profile(&stranger).await.err();
    assert!(matches!(refused, Some(AccountError::Denied)), "{refused:?}");
    running.shutdown().await.unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}

#[tokio::test]
async fn a_service_bound_to_another_guard_fails_start_as_a_configuration_error() {
    let directory = scratch();
    let (service, url) = service(&directory).await;
    assert!(service.set_guard("shop"));
    assert!(
        service.set_guard("shop"),
        "binding the same guard again holds"
    );
    let accounts = FlyAccounts::new("/account", "/t/{tenant}/admin", service).unwrap();
    let accounts = Arc::new(accounts.with_guard("admin").unwrap());
    let message = harness(&url, accounts)
        .boot()
        .await
        .err()
        .expect("a service bound to `shop` cannot serve the `admin` accounts")
        .to_string();
    assert!(message.contains("bound to another guard"), "{message}");
    assert!(message.contains("`admin`"), "{message}");
    std::fs::remove_dir_all(directory).unwrap();
}
