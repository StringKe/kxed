//! `migrate_of`、`seed_of` 与 `--connection <name>`：命令只作用于选中的具名库，主库与其他具名库不受影响，服务进程启动时迁移具名库但不播种。

use super::{Migrator, NOTES, TAGS, database_url, registration, rows, state};
use kxed_core::command::{CommandProcess, Output, ParsedArgs};
use kxed_core::plugin::PluginManager;
use kxed_core::{AppCtx, AppErr, ConfigLoader};
use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection, Statement};
use kxed_plugins::seaorm::{
    AppCtxDatabase, MigrationLock, NamedMigrations, NamedSeeders, SeaOrmPlugin, Seed, Seeder,
};

pub(crate) struct VisitSeeder;

impl Seeder for VisitSeeder {
    async fn run(seed: &Seed<'_>) -> Result<(), AppErr> {
        seed.db()
            .await?
            .execute_unprepared("INSERT INTO notes (id) VALUES (7)")
            .await?;
        Ok(())
    }
}

struct BrokenSeeder;

impl Seeder for BrokenSeeder {
    async fn run(seed: &Seed<'_>) -> Result<(), AppErr> {
        seed.db()
            .await?
            .execute_unprepared("INSERT INTO tags (id) VALUES (8)")
            .await?;
        Err(AppErr::unprocessable("scripted analytics seeder failure"))
    }
}

pub(crate) fn analytics_url(directory: &tempfile::TempDir) -> String {
    format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("analytics.sqlite").display()
    )
}

pub(crate) async fn try_boot(
    primary: &str,
    analytics: &str,
    plugin: SeaOrmPlugin,
    command: bool,
) -> Result<PluginManager, kxed_core::plugin::PluginError> {
    let repository = ConfigLoader::testing()
        .with_override("database.url", primary)
        .unwrap()
        .with_override("database.connections.analytics.url", analytics)
        .unwrap()
        .with_override("database.connections.reports.url", "sqlite::memory:")
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    if command {
        manager.provide_framework_state(CommandProcess).unwrap();
    }
    manager.register(plugin).unwrap();
    manager.boot().await?;
    Ok(manager)
}

pub(crate) async fn boot(
    directory: &tempfile::TempDir,
    plugin: SeaOrmPlugin,
    command: bool,
) -> PluginManager {
    let (primary, analytics) = (database_url(directory), analytics_url(directory));
    try_boot(&primary, &analytics, plugin, command)
        .await
        .unwrap()
}

pub(crate) fn plugin() -> SeaOrmPlugin {
    let lock = || MigrationLock::new("kxed.seaorm.named");
    SeaOrmPlugin::new()
        .migrate::<Migrator>(lock())
        .migrate_of::<Migrator>("analytics", lock())
        .seed_of::<VisitSeeder>("analytics")
}

pub(crate) async fn run(
    manager: &PluginManager,
    path: &[&str],
    args: &[(&'static str, &str)],
    seed: bool,
) -> Result<Output, AppErr> {
    let mut parsed = ParsedArgs::new();
    for &(name, value) in args {
        parsed.push(name, value);
    }
    if seed {
        parsed.set_flag("seed");
    }
    let registration = registration(path);
    let command = (registration.parse)(&parsed).expect("arguments parse");
    let ctx = AppCtx::new(manager.app_state());
    (registration.check)(&*command, &ctx).await?;
    (registration.run)(command, ctx).await
}

pub(crate) const ON: [(&str, &str); 1] = [("connection", "analytics")];

async fn on_analytics(manager: &PluginManager, path: &[&str]) -> Vec<Vec<String>> {
    rows(run(manager, path, &ON, false).await.unwrap())
}

async fn scalar(db: &DatabaseConnection, sql: &str) -> i64 {
    let statement = Statement::from_string(db.get_database_backend(), sql);
    let row = db.query_one_raw(statement).await.unwrap().unwrap();
    row.try_get_by_index::<i64>(0).unwrap()
}

async fn tables(manager: &PluginManager, connection: Option<&str>, name: &str) -> i64 {
    let ctx = AppCtx::new(manager.app_state());
    let db = match connection {
        Some(connection) => ctx.db_of(connection).unwrap(),
        None => ctx.db().unwrap(),
    };
    let sql =
        format!("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = '{name}'");
    scalar(&db, &sql).await
}

#[tokio::test]
async fn commands_with_a_connection_act_on_that_database_only() {
    let directory = tempfile::tempdir().unwrap();
    let mut manager = boot(&directory, plugin(), true).await;
    let pending = vec![state(NOTES, "pending"), state(TAGS, "pending")];
    assert_eq!(
        on_analytics(&manager, &["migrate", "status"]).await,
        pending
    );

    let one = [("connection", "analytics"), ("steps", "1")];
    let first = run(&manager, &["migrate", "up"], &one, false)
        .await
        .unwrap();
    assert_eq!(rows(first), vec![vec![NOTES.to_owned()]]);
    let applied = vec![state(NOTES, "applied"), state(TAGS, "pending")];
    assert_eq!(
        on_analytics(&manager, &["migrate", "status"]).await,
        applied
    );
    assert_eq!(tables(&manager, Some("analytics"), "notes").await, 1);
    assert_eq!(tables(&manager, None, "notes").await, 0);
    let main = rows(
        run(&manager, &["migrate", "status"], &[], false)
            .await
            .unwrap(),
    );
    assert_eq!(main, pending, "the main database keeps its own status");

    assert_eq!(
        on_analytics(&manager, &["migrate", "up"]).await,
        vec![vec![TAGS.to_owned()]]
    );
    let down = run(&manager, &["migrate", "down"], &one, false)
        .await
        .unwrap();
    assert_eq!(rows(down), vec![vec![TAGS.to_owned()]]);
    assert_eq!(tables(&manager, Some("analytics"), "tags").await, 0);

    let reset = on_analytics(&manager, &["migrate", "reset"]).await;
    assert_eq!(reset, vec![vec![NOTES.to_owned()]]);
    let refreshed = on_analytics(&manager, &["migrate", "refresh"]).await;
    assert_eq!(refreshed.len(), 2);
    let ctx = AppCtx::new(manager.app_state());
    let analytics = ctx.db_of("analytics").unwrap();
    analytics
        .execute_unprepared("CREATE TABLE stray (id INTEGER)")
        .await
        .unwrap();
    let fresh = on_analytics(&manager, &["migrate", "fresh"]).await;
    assert_eq!(fresh.len(), 2);
    assert_eq!(tables(&manager, Some("analytics"), "stray").await, 0);
    assert_eq!(tables(&manager, None, "notes").await, 0);
    manager.shutdown().await.unwrap();
}

/// 服务进程启动时按登记迁移具名库与主库；seeder 只作为 state 发布，启动不执行。
#[tokio::test]
async fn a_serving_process_migrates_named_databases_on_start_without_seeding() {
    let directory = tempfile::tempdir().unwrap();
    let mut manager = boot(&directory, plugin(), false).await;
    for connection in [None, Some("analytics")] {
        assert_eq!(tables(&manager, connection, "tags").await, 1);
    }
    let ctx = AppCtx::new(manager.app_state());
    let analytics = ctx.db_of("analytics").unwrap();
    assert_eq!(scalar(&analytics, "SELECT COUNT(*) FROM notes").await, 0);

    let state = manager.app_state();
    let migrations = state.get::<NamedMigrations>().unwrap();
    assert!(migrations.get("analytics").is_some() && migrations.get("reports").is_none());
    let seeders = state
        .get::<NamedSeeders>()
        .unwrap()
        .get("analytics")
        .unwrap();
    assert_eq!(seeders.names(), ["VisitSeeder"]);
    assert_eq!(seeders.run(&ctx, None).await.unwrap(), ["VisitSeeder"]);
    assert_eq!(scalar(&analytics, "SELECT COUNT(*) FROM notes").await, 1);
    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn db_seed_and_the_seed_flag_write_to_the_selected_database() {
    let directory = tempfile::tempdir().unwrap();
    let mut manager = boot(&directory, plugin(), true).await;
    on_analytics(&manager, &["migrate", "up"]).await;
    let seeded = run(&manager, &["db", "seed"], &ON, false).await.unwrap();
    assert_eq!(rows(seeded), vec![vec!["VisitSeeder".to_owned()]]);
    let analytics = AppCtx::new(manager.app_state()).db_of("analytics").unwrap();
    assert_eq!(scalar(&analytics, "SELECT COUNT(*) FROM notes").await, 1);

    let only = [("connection", "analytics"), ("class", "Missing")];
    let unknown = run(&manager, &["db", "seed"], &only, false)
        .await
        .unwrap_err();
    assert_eq!(unknown.code(), Some("seeder_not_found"));

    let fresh = run(&manager, &["migrate", "fresh"], &ON, true)
        .await
        .unwrap();
    let last = rows(fresh).pop().unwrap();
    assert_eq!(last, vec!["seeded".to_owned(), "VisitSeeder".to_owned()]);
    assert_eq!(scalar(&analytics, "SELECT COUNT(*) FROM notes").await, 1);
    let main = run(&manager, &["db", "seed"], &[], false)
        .await
        .unwrap_err();
    assert_eq!(
        main.code(),
        Some("seeder_not_registered"),
        "no seeder for the main database"
    );
    manager.shutdown().await.unwrap();
}

/// 具名库上的 seeder 失败：它写的行随事务回滚，`--seed` 把已完成的迁移步骤列出后再报错。
#[tokio::test]
async fn a_failing_named_seeder_rolls_back_its_database() {
    let directory = tempfile::tempdir().unwrap();
    let lock = MigrationLock::new("kxed.seaorm.named");
    let plugin = SeaOrmPlugin::new()
        .migrate_of::<Migrator>("analytics", lock)
        .seed_of::<BrokenSeeder>("analytics");
    let mut manager = boot(&directory, plugin, true).await;
    on_analytics(&manager, &["migrate", "up"]).await;
    let error = run(&manager, &["db", "seed"], &ON, false)
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("scripted analytics seeder failure")
    );
    let analytics = AppCtx::new(manager.app_state()).db_of("analytics").unwrap();
    assert_eq!(scalar(&analytics, "SELECT COUNT(*) FROM tags").await, 0);

    let output = run(&manager, &["migrate", "fresh"], &ON, true)
        .await
        .unwrap();
    assert!(output.is_failed());
    manager.shutdown().await.unwrap();
}
