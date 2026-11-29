use kxed_core::command::CommandProcess;
use kxed_core::plugin::AppState;
use kxed_core::push_spi::{
    InboxRefreshFuture, InstalledUserPush, UserNotice, UserPush, UserPushFuture,
};
pub use kxed_core::testing::EVENT_LIMIT;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{GuardName, Uid};
use kxed_plugins::notify::{NotifyStore, Recipient};
use kxed_plugins::seaorm::sea_orm::sea_query::{Alias, DynIden, IntoIden};
use kxed_plugins::seaorm::sea_orm_migration::async_trait::async_trait;
use kxed_plugins::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
use kxed_plugins::seaorm::{MigrationLock, SeaOrmMigrations, SeaOrmPlugin};
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;

pub fn user(subject: &str) -> Recipient {
    Recipient::user_of(GuardName::new("user").unwrap(), subject)
}

pub async fn until_async(what: &str, mut ready: impl AsyncFnMut() -> bool) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while !ready().await {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

pub struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        NotifyStore::migrations()
    }

    fn migration_table_name() -> DynIden {
        Alias::new("kxed_mail_notify_test_migrations").into_iden()
    }
}

#[derive(Clone, Default)]
pub struct FakePush;

impl FakePush {
    pub fn new() -> Self {
        Self
    }

    pub fn installed(&self) -> InstalledUserPush {
        InstalledUserPush::new(Arc::new(self.clone()))
    }
}

impl UserPush for FakePush {
    fn push(&self, _state: &AppState, _uid: Uid, _notice: UserNotice) -> UserPushFuture {
        Box::pin(std::future::ready(Ok(true)))
    }

    fn refresh_inbox(&self, _state: &AppState, _uid: Uid, _id: &str) -> InboxRefreshFuture {
        Box::pin(std::future::ready(()))
    }
}

pub struct TestDb {
    pub url: String,
    _dir: TempDir,
}

pub fn sqlite() -> TestDb {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("mail.db").display());
    TestDb { url, _dir: dir }
}

pub fn seaorm() -> SeaOrmPlugin {
    SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("kxed-mail-notify-tests"))
}

pub async fn manual_with(harness: PluginHarness) -> RunningPluginHarness {
    let running = harness.state(CommandProcess).boot().await.unwrap();
    let migrations = running.require_state::<SeaOrmMigrations>().unwrap();
    migrations.up(None).await.unwrap();
    running
}
