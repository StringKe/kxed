//! 应用自己构造账户 service 时 guard 只在 `FlyAccounts::with_guard` 写一次：start 把它交给 service，按 viewer 读写账户的方法随之不认别的 guard；service 已绑定别的 guard 时 start 报配置错误。

use super::commands::scratch;
use super::seaorm::{Migrator, PASSWORD};
use crate::livecell::{FlyAccountCapability, FlyAccountPlugin, FlyAccounts, FlyIdentityService};
use crate::seaorm::sea_orm::Database;
use crate::seaorm::{MigrationLock, SeaOrmPlugin};
use kxed_core::crypto::{AppKey, AppKeyRing};
use kxed_core::plugin::{Plugin, PluginDeclaration, PluginResult, PluginRun};
use kxed_core::testing::PluginHarness;
use kxed_livecell::Viewer;
use kxed_livecell::fly::account::{AccountError, AccountService, NewAccount};
use std::path::Path;
use std::sync::Arc;

async fn service(directory: &Path) -> (FlyIdentityService, String) {
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.join("fly.sqlite").display()
    );
    let db = Database::connect(url.as_str()).await.unwrap();
    let keyring = AppKeyRing::new(AppKey::from_bytes(&[7; 64]).unwrap(), Vec::new());
    let service = FlyIdentityService::for_seaorm(db, keyring, "kxed", super::seaorm::tables())
        .await
        .unwrap();
    (service, url)
}

fn harness(url: &str, accounts: Arc<FlyAccounts>) -> PluginHarness {
    let app_key =
        "ASdJc5G/2QMhR3mTse8JI0FnidPxHzlDYYfZ8xEvSWOB58kzEX9Zg+HHORNxr4njwScJU7Gf+cMhB1mzke/JIw=="
            .to_owned();
    let migrate = SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("fly.tests"));
    PluginHarness::new()
        .config_override("app.key", app_key.as_str())
        .config_override("database.url", url)
        .plugin(migrate)
        .bundle(FlyAccountPlugin::database(accounts))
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
    assert_eq!(service.profile(&own).await.unwrap().identifier, "grace");
    // 另一套用户体系里同一个数字是另一个人，service 不认它。
    let stranger = Viewer::authenticated(subject).with_guard("user");
    let refused = service.profile(&stranger).await.err();
    assert!(matches!(refused, Some(AccountError::Denied)), "{refused:?}");
    running.shutdown().await.unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}

/// 绑定是 start 的最后一步：start 在读到非法 CSP 时中途失败，回滚后 service 没有绑定，换一个 guard 的 `FlyAccounts` 照常启动。
#[tokio::test]
async fn a_start_that_fails_midway_leaves_the_service_unbound() {
    let directory = scratch();
    let (service, url) = service(&directory).await;
    let service = Arc::new(service);
    let first = FlyAccounts::new("/account", "/t/{tenant}/admin", service.clone()).unwrap();
    let first = Arc::new(first.with_guard("admin").unwrap());
    let message = harness(&url, first)
        .config_override(
            "livecell.content_security_policy",
            "default-src 'self'\r\nx: 1",
        )
        .boot()
        .await
        .err()
        .expect("a header value with a line break fails start")
        .to_string();
    assert!(message.contains("content_security_policy"), "{message}");
    let second = FlyAccounts::new("/account", "/t/{tenant}/admin", service.clone()).unwrap();
    let second = Arc::new(second.with_guard("shop").unwrap());
    let mut running = harness(&url, second).boot().await.unwrap();
    assert!(!service.set_guard("admin"), "the second start bound `shop`");
    running.shutdown().await.unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}

/// 排在 Fly 之后、start 必然失败的业务 plugin：回滚时 Fly 的 start 已经成功。
struct FailsAfterFly;

impl Plugin for FailsAfterFly {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.require_capability::<FlyAccountCapability>();
    }

    async fn start(&mut self, _ctx: PluginRun) -> PluginResult {
        Err("a later plugin fails start".into())
    }
}

/// Fly 已经 start 成功、之后的 plugin 失败引起回滚，或者正常停机：shutdown 撤回绑定，同一个 service 换 guard 照常启动。
#[tokio::test]
async fn rollback_and_shutdown_after_fly_started_release_the_binding() {
    let directory = scratch();
    let (service, url) = service(&directory).await;
    let service = Arc::new(service);
    let first = FlyAccounts::new("/account", "/t/{tenant}/admin", service.clone()).unwrap();
    let first = Arc::new(first.with_guard("admin").unwrap());
    let message = harness(&url, first.clone())
        .plugin(FailsAfterFly)
        .boot()
        .await
        .err()
        .expect("the later plugin fails start")
        .to_string();
    assert!(message.contains("a later plugin fails start"), "{message}");
    let second = FlyAccounts::new("/account", "/t/{tenant}/admin", service.clone()).unwrap();
    let second = Arc::new(second.with_guard("shop").unwrap());
    let mut running = harness(&url, second).boot().await.unwrap();
    assert!(!service.set_guard("admin"), "the second start bound `shop`");
    running.shutdown().await.unwrap();
    let mut running = harness(&url, first.clone()).boot().await.unwrap();
    assert!(!service.set_guard("shop"), "the third start bound `admin`");
    running.shutdown().await.unwrap();
    // 停机既卸载了同一个 FlyAccounts（否则再 start 报已安装），也撤回了绑定。
    let mut running = harness(&url, first).boot().await.unwrap();
    running.shutdown().await.unwrap();
    // 撤回后仍被别处持有的 service 不再按 viewer 读写，解绑前的 guard 也是 503 的 Unavailable，不说成无权。
    let viewer = Viewer::authenticated("1").with_guard("admin");
    let refused = service.profile(&viewer).await.err();
    assert!(
        matches!(refused, Some(AccountError::Unavailable)),
        "{refused:?}"
    );
    assert!(service.set_guard("shop"), "shutdown released `admin`");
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
