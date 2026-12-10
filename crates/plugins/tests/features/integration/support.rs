use kxed_core::command::{command_registrations, CommandProcess, Output, ParsedArgs};
pub use kxed_core::testing::EVENT_LIMIT;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::seaorm::sea_orm::sea_query::{Alias, DynIden, IntoIden};
use kxed_plugins::seaorm::sea_orm_migration::async_trait::async_trait;
use kxed_plugins::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
use kxed_plugins::seaorm::{MigrationLock, SeaOrmMigrations, SeaOrmPlugin};
use kxed_plugins::settings::{FeatureRollout, SettingsPlugin};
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

pub struct Migrator;

/// 真实库轮次与其他 crate 的测试共用一个库：独立的迁移记录表让回滚与重建只看到本 crate 的迁移。
#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        let mut migrations = kxed_plugins::seaorm::audit::history_migrations();
        migrations.extend(SettingsPlugin::migrations());
        migrations
    }

    fn migration_table_name() -> DynIden {
        Alias::new("kxed_features_test_migrations").into_iden()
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
        dir.path().join("features.db").display()
    );
    TestDb { url, _dir: dir }
}

pub fn seaorm() -> SeaOrmPlugin {
    SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("kxed-features-tests"))
}

/// 测试共用的三个开关：`beta` 按 10% 放量，`launched` 全部打开，`dark` 全部关闭。
pub fn declared() -> SettingsPlugin {
    SettingsPlugin::new()
        .with_feature("beta", FeatureRollout::percent(10))
        .with_feature("launched", FeatureRollout::all())
        .with_feature("dark", FeatureRollout::none())
}

/// 服务进程：启动时自动迁移并读表，每 10ms 重读一次覆盖表。
pub fn serving(url: &str) -> PluginHarness {
    PluginHarness::new()
        .config_override("database.url", url)
        .config_override("settings.refresh_interval", "10ms")
        .plugin(seaorm())
        .plugin(declared())
}

/// 同 [`serving`]，覆盖的写入与删除写审计记录。
pub fn audited(url: &str) -> PluginHarness {
    PluginHarness::new()
        .config_override("database.url", url)
        .config_override("settings.refresh_interval", "10ms")
        .plugin(seaorm())
        .plugin(declared().with_audit_log())
}

/// 命令进程：不读表、不重读，第一次判定时才读；迁移由测试手动执行。
pub async fn command_process(url: &str) -> RunningPluginHarness {
    let running = serving(url).state(CommandProcess).boot().await.unwrap();
    let migrations = running.require_state::<SeaOrmMigrations>().unwrap();
    migrations.up(None).await.unwrap();
    running
}

pub async fn run(ctx: &AppCtx, path: &[&str], args: &ParsedArgs) -> Result<Output, AppErr> {
    let registration = command_registrations()
        .into_iter()
        .find(|registration| registration.path == path)
        .unwrap_or_else(|| panic!("{path:?} is declared"));
    let parsed = (registration.parse)(args).unwrap();
    (registration.run)(parsed, ctx.clone()).await
}

pub fn args(pairs: &[(&'static str, &str)]) -> ParsedArgs {
    let mut args = ParsedArgs::new();
    for &(name, value) in pairs {
        args.push(name, value);
    }
    args
}
