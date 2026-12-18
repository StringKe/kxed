use super::{declared, SUITE};
use kxed_core::command::CommandProcess;
use kxed_core::testing::{PluginHarness, PluginHarnessError, RunningPluginHarness, EVENT_LIMIT};
use kxed_plugins::seaorm::sea_orm::sea_query::{Alias, DynIden, IntoIden};
use kxed_plugins::seaorm::sea_orm_migration::async_trait::async_trait;
use kxed_plugins::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
use kxed_plugins::seaorm::{MigrationLock, SeaOrmMigrations, SeaOrmPlugin};
use kxed_plugins::settings::SettingsPlugin;
use std::time::Duration;
use tempfile::TempDir;

pub async fn until_async(what: &str, mut ready: impl AsyncFnMut() -> bool) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while !ready().await {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

struct Migrator<const AUDIT: bool>;

/// 真实库轮次与其他 crate 的测试共用一个库：独立的迁移记录表让回滚与重建只看到本 crate 的迁移。
#[async_trait]
impl<const AUDIT: bool> MigratorTrait for Migrator<AUDIT> {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        let mut migrations = if AUDIT {
            kxed_plugins::seaorm::audit::history_migrations()
        } else {
            Vec::new()
        };
        migrations.extend(SettingsPlugin::migrations());
        migrations
    }

    fn migration_table_name() -> DynIden {
        let suffix = if AUDIT { "" } else { "_bare" };
        Alias::new(format!("kxed_{SUITE}{suffix}_test_migrations")).into_iden()
    }
}

/// 临时目录里的一个 SQLite 文件库；目录随值释放。
pub struct TestDb {
    pub url: String,
    _dir: TempDir,
}

pub fn sqlite() -> TestDb {
    let dir = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join(format!("{SUITE}.db")).display()
    );
    TestDb { url, _dir: dir }
}

pub fn seaorm() -> SeaOrmPlugin {
    SeaOrmPlugin::new().migrate::<Migrator<true>>(MigrationLock::new(format!("kxed-{SUITE}-tests")))
}

pub async fn assert_missing_audit_table() {
    let db = sqlite();
    let lock = MigrationLock::new(format!("kxed-{SUITE}-bare-tests"));
    let harness = PluginHarness::new()
        .config_override("database.url", &db.url)
        .plugin(
            SeaOrmPlugin::new()
                .migrate::<Migrator<false>>(lock)
                .without_plugin_migrations(),
        )
        .plugin(declared().with_audit_log());
    let error = start_error(harness).await.to_string();
    assert!(error.contains("audit::history_migrations()"), "{error}");
}

fn harness(url: &str, plugin: SettingsPlugin) -> PluginHarness {
    PluginHarness::new()
        .config_override("database.url", url)
        .config_override("settings.refresh_interval", "10ms")
        .plugin(seaorm())
        .plugin(plugin)
}

pub fn serving(url: &str) -> PluginHarness {
    harness(url, declared())
}

pub fn audited(url: &str) -> PluginHarness {
    harness(url, declared().with_audit_log())
}

/// 命令进程：不读表、不重读，第一次读取时才读；迁移由测试手动执行。
pub async fn command_process(url: &str) -> RunningPluginHarness {
    let running = serving(url).state(CommandProcess).boot().await.unwrap();
    let migrations = running.require_state::<SeaOrmMigrations>().unwrap();
    migrations.up(None).await.unwrap();
    running
}

pub async fn start_error(harness: PluginHarness) -> PluginHarnessError {
    match harness.boot().await {
        Ok(mut running) => {
            running.shutdown().await.unwrap();
            panic!("boot must fail closed");
        }
        Err(error) => error,
    }
}

/// 回滚全部迁移再执行一次：证明 `down` 可用，并让每次运行从空表开始。
pub async fn reset(url: &str) {
    let mut running = command_process(url).await;
    let migrations = running.require_state::<SeaOrmMigrations>().unwrap();
    let all = migrations.status().await.unwrap().len();
    assert_eq!(migrations.reset().await.unwrap().len(), all);
    assert_eq!(migrations.up(None).await.unwrap().len(), all);
    running.shutdown().await.unwrap();
}
