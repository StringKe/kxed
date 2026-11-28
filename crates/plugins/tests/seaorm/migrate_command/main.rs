//! `migrate` 与 `db seed` 命令经登记的 `CommandRegistration` 解析与执行：命令进程启动时不自动迁移，并发 `up` 在迁移锁下串行。
#![cfg(all(feature = "seaorm-sqlite", feature = "seaorm-migration"))]

mod named;
mod named_refused;
mod reset;
mod rollback;
mod seed;

use kxed_core::command::{
    command_registrations, owner_of, Cell, CommandProcess, CommandRegistration, CommandTier,
    Output, ParsedArgs,
};
use kxed_core::plugin::PluginManager;
use kxed_core::{AppCtx, AppErr, ConfigLoader, StatusCode};
use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, Statement};
use kxed_plugins::seaorm::sea_orm_migration::async_trait::async_trait;
use kxed_plugins::seaorm::sea_orm_migration::{
    MigrationName, MigrationTrait, MigratorTrait, SchemaManager,
};
use kxed_plugins::seaorm::{DatabaseConfig, MigrationLock, SeaOrmPlugin};

const NOTES: &str = "m20261011_000001_create_notes";
const TAGS: &str = "m20261011_000002_create_tags";

struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(Create(NOTES, "notes")),
            Box::new(Create(TAGS, "tags")),
        ]
    }
}

struct Create(&'static str, &'static str);

impl MigrationName for Create {
    fn name(&self) -> &str {
        self.0
    }
}

/// 不带 `IF NOT EXISTS`：并发的第二次执行若没有排队，这条 DDL 直接失败。
#[async_trait]
impl MigrationTrait for Create {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let sql = format!("CREATE TABLE {} (id INTEGER NOT NULL PRIMARY KEY)", self.1);
        manager
            .get_connection()
            .execute_unprepared(&sql)
            .await
            .map(drop)
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let sql = format!("DROP TABLE {}", self.1);
        manager
            .get_connection()
            .execute_unprepared(&sql)
            .await
            .map(drop)
    }
}

fn database_url(directory: &tempfile::TempDir) -> String {
    format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("app.sqlite").display()
    )
}

async fn boot(url: &str, plugin: SeaOrmPlugin, command: bool) -> PluginManager {
    let repository = ConfigLoader::testing()
        .with_override("database.url", url)
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    if command {
        manager.provide_framework_state(CommandProcess).unwrap();
    }
    manager.register(plugin).unwrap();
    manager.boot().await.unwrap();
    manager
}

fn migrating() -> SeaOrmPlugin {
    SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("kxed.seaorm.command"))
}

fn registration(path: &[&str]) -> &'static CommandRegistration {
    command_registrations()
        .into_iter()
        .find(|registration| registration.path == path)
        .unwrap_or_else(|| panic!("command {path:?} is registered"))
}

async fn call(
    manager: &PluginManager,
    path: &[&str],
    args: &[(&'static str, &str)],
) -> Result<Output, AppErr> {
    let mut parsed = ParsedArgs::new();
    for &(name, value) in args {
        parsed.push(name, value);
    }
    let registration = registration(path);
    let command = (registration.parse)(&parsed).expect("arguments parse");
    let ctx = AppCtx::new(manager.app_state());
    // 与分发器同一次序：`check` 通过后才执行命令体。
    (registration.check)(&*command, &ctx).await?;
    (registration.run)(command, ctx).await
}

fn rows(output: Output) -> Vec<Vec<String>> {
    match output {
        Output::Table(table) => table
            .rows()
            .iter()
            .map(|row| row.iter().map(Cell::text).collect())
            .collect(),
        other => panic!("expected a table, got {other:?}"),
    }
}

async fn status(manager: &PluginManager) -> Vec<Vec<String>> {
    rows(call(manager, &["migrate", "status"], &[]).await.unwrap())
}

async fn up(manager: &PluginManager, args: &[(&'static str, &str)]) -> Vec<Vec<String>> {
    rows(call(manager, &["migrate", "up"], args).await.unwrap())
}

async fn down(manager: &PluginManager, steps: &str) -> Vec<Vec<String>> {
    rows(
        call(manager, &["migrate", "down"], &[("steps", steps)])
            .await
            .unwrap(),
    )
}

fn state(name: &str, status: &str) -> Vec<String> {
    vec![name.to_owned(), status.to_owned()]
}

async fn tables(manager: &PluginManager, name: &str) -> i64 {
    let db = manager.app_state().get::<DatabaseConnection>().unwrap();
    let sql =
        format!("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = '{name}'");
    let row = db
        .query_one_raw(Statement::from_string(db.get_database_backend(), sql))
        .await
        .unwrap()
        .unwrap();
    row.try_get_by_index::<i64>(0).unwrap()
}

#[test]
fn the_commands_belong_to_the_seaorm_plugin_and_every_writer_but_up_is_destructive() {
    let owner = [owner_of::<SeaOrmPlugin>()];
    for (path, destructive) in [
        (["migrate", "status"], false),
        (["migrate", "up"], false),
        (["migrate", "down"], true),
        (["migrate", "reset"], true),
        (["migrate", "refresh"], true),
        (["migrate", "fresh"], true),
        (["db", "seed"], true),
    ] {
        let registration = registration(&path);
        assert_eq!(registration.tier, CommandTier::Boot, "{path:?}");
        assert_eq!(registration.destructive, destructive, "{path:?}");
        assert!(registration.is_visible_to(&owner), "{path:?}");
        assert!(!registration.is_visible_to(&[]), "{path:?}");
    }
}

#[tokio::test]
async fn a_command_process_reports_status_without_migrating() {
    let directory = tempfile::tempdir().unwrap();
    let mut manager = boot(&database_url(&directory), migrating(), true).await;
    let pending = vec![state(NOTES, "pending"), state(TAGS, "pending")];
    assert_eq!(status(&manager).await, pending);
    assert_eq!(status(&manager).await, pending);
    assert_eq!(tables(&manager, "notes").await, 0);
    assert_eq!(tables(&manager, "seaql_migrations").await, 0);
    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_serving_process_still_migrates_on_start() {
    let directory = tempfile::tempdir().unwrap();
    let mut manager = boot(&database_url(&directory), migrating(), false).await;
    assert_eq!(
        status(&manager).await,
        vec![state(NOTES, "applied"), state(TAGS, "applied")]
    );
    assert_eq!(tables(&manager, "tags").await, 1);
    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn up_and_down_report_the_migrations_they_ran() {
    let directory = tempfile::tempdir().unwrap();
    let mut manager = boot(&database_url(&directory), migrating(), true).await;
    assert_eq!(
        up(&manager, &[("steps", "1")]).await,
        vec![vec![NOTES.to_owned()]]
    );
    assert_eq!(
        status(&manager).await,
        vec![state(NOTES, "applied"), state(TAGS, "pending")]
    );
    assert_eq!(up(&manager, &[]).await, vec![vec![TAGS.to_owned()]]);
    let again = call(&manager, &["migrate", "up"], &[]).await.unwrap();
    match &again {
        Output::Table(table) => assert_eq!(table.empty_message(), "Nothing to migrate."),
        other => panic!("expected a table, got {other:?}"),
    }
    assert!(rows(again).is_empty());

    assert_eq!(down(&manager, "1").await, vec![vec![TAGS.to_owned()]]);
    assert_eq!(tables(&manager, "tags").await, 0);
    assert_eq!(down(&manager, "5").await, vec![vec![NOTES.to_owned()]]);
    assert_eq!(
        status(&manager).await,
        vec![state(NOTES, "pending"), state(TAGS, "pending")]
    );

    // 步数的范围在解析期判定：`0` 到不了命令体，也不会被当成「没有可回滚的迁移」。
    for path in [["migrate", "down"], ["migrate", "up"]] {
        let mut zero = ParsedArgs::new();
        zero.push("steps", "0");
        let Err(refused) = (registration(&path).parse)(&zero) else {
            panic!("{path:?} accepted --steps 0");
        };
        assert_eq!(refused.arg, "steps", "{path:?}");
        assert!(refused.message.contains("must be in 1.."), "{refused}");
    }
    manager.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_ups_run_each_migration_once() {
    let directory = tempfile::tempdir().unwrap();
    let url = database_url(&directory);
    // 两个进程各自的连接池；依次启动，避免两个池同时首次切 WAL 时 BUSY，与迁移无关。
    let mut first = boot(&url, migrating(), true).await;
    let mut second = boot(&url, migrating(), true).await;
    let (a, b) = tokio::join!(
        call(&first, &["migrate", "up"], &[]),
        call(&second, &["migrate", "up"], &[])
    );
    let mut reports = [rows(a.unwrap()), rows(b.unwrap())];
    reports.sort();
    assert_eq!(
        reports,
        [vec![], vec![vec![NOTES.to_owned()], vec![TAGS.to_owned()]]]
    );
    assert_eq!(
        status(&second).await,
        vec![state(NOTES, "applied"), state(TAGS, "applied")]
    );
    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}

/// 应用自己建好的池交给 `from_connection` 后，迁移仍归 plugin：命令进程不迁移，服务进程照常迁移，`migrate up` 可用。
#[tokio::test]
async fn a_supplied_connection_keeps_the_migration_contract() {
    for command in [true, false] {
        let directory = tempfile::tempdir().unwrap();
        let url = database_url(&directory);
        let supplied = ConfigLoader::testing()
            .with_override("database.url", url.as_str())
            .unwrap()
            .load()
            .unwrap()
            .config::<DatabaseConfig>()
            .unwrap()
            .connect()
            .await
            .unwrap();
        let plugin = SeaOrmPlugin::from_connection(supplied)
            .migrate::<Migrator>(MigrationLock::new("kxed.seaorm.command"));
        let mut manager = boot(&url, plugin, command).await;
        if command {
            assert_eq!(tables(&manager, "notes").await, 0);
            let applied = vec![vec![NOTES.to_owned()], vec![TAGS.to_owned()]];
            assert_eq!(up(&manager, &[]).await, applied);
        }
        assert_eq!(tables(&manager, "tags").await, 1, "command = {command}");
        manager.shutdown().await.unwrap();
    }
}

/// 内存库只在命令进程自己这里：三条命令都以 503 拒绝，不在这份空库上迁移，也不把它的状态报成结果。
#[tokio::test]
async fn an_in_memory_database_refuses_every_migrate_command() {
    let mut manager = boot("sqlite::memory:", migrating(), true).await;
    let none: &[(&'static str, &str)] = &[];
    let one: &[(&'static str, &str)] = &[("steps", "1")];
    for (path, args) in [
        (["migrate", "status"], none),
        (["migrate", "up"], none),
        (["migrate", "down"], one),
    ] {
        let error = call(&manager, &path, args).await.unwrap_err();
        assert_eq!(error.status(), StatusCode::SERVICE_UNAVAILABLE, "{path:?}");
        assert!(
            error.to_string().contains("process-local"),
            "{path:?}: {error}"
        );
    }
    assert_eq!(tables(&manager, "notes").await, 0);
    assert_eq!(tables(&manager, "seaql_migrations").await, 0);
    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn without_a_migrator_the_commands_explain_how_to_register_one() {
    let directory = tempfile::tempdir().unwrap();
    let mut manager = boot(&database_url(&directory), SeaOrmPlugin::new(), true).await;
    for path in [["migrate", "status"], ["migrate", "up"]] {
        let error = call(&manager, &path, &[]).await.unwrap_err();
        // 缺一项登记是调用方能改的事：422 加稳定 code，不是固定文案的 500。
        assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY, "{path:?}");
        assert_eq!(error.code(), Some("migration_not_registered"), "{path:?}");
        assert!(
            error.to_string().contains("SeaOrmPlugin has no migrator"),
            "{path:?}: {error}"
        );
    }
    manager.shutdown().await.unwrap();
}
