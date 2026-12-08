//! SeaORM `migrate up/down/reset/refresh/fresh --dry-run` 与 `db seed --dry-run` 真库零副作用测试。
#![cfg(all(feature = "seaorm-migration", feature = "seaorm-sqlite"))]

use crate::seaorm::{AppCtxDatabase, MigrationLock, SeaOrmMigrations, SeaOrmPlugin, Seed, Seeder};
use kxed_core::command::{command_registrations, CommandProcess, Output, ParsedArgs, Table};
use kxed_core::plugin::PluginManager;
use kxed_core::{AppCtx, AppErr, ConfigLoader};
use sea_orm::{ConnectionTrait, DbErr, Statement};
use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::{MigrationName, MigrationTrait, MigratorTrait, SchemaManager};
use std::sync::atomic::{AtomicU32, Ordering};

static SEED_RUNS: AtomicU32 = AtomicU32::new(0);

struct DryRunMigrator;

#[async_trait]
impl MigratorTrait for DryRunMigrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(CreateItems), Box::new(CreateTags)]
    }
}

struct CreateItems;

impl MigrationName for CreateItems {
    fn name(&self) -> &str {
        "m20261208_000001_create_items"
    }
}

#[async_trait]
impl MigrationTrait for CreateItems {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL)")
            .await
            .map(drop)
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("DROP TABLE items")
            .await
            .map(drop)
    }
}

struct CreateTags;

impl MigrationName for CreateTags {
    fn name(&self) -> &str {
        "m20261208_000002_create_tags"
    }
}

#[async_trait]
impl MigrationTrait for CreateTags {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("CREATE TABLE tags (id INTEGER PRIMARY KEY, label TEXT NOT NULL)")
            .await
            .map(drop)
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("DROP TABLE tags")
            .await
            .map(drop)
    }
}

struct FirstSeeder;

impl Seeder for FirstSeeder {
    async fn run(seed: &Seed<'_>) -> Result<(), AppErr> {
        SEED_RUNS.fetch_add(1, Ordering::SeqCst);
        seed.db()
            .await?
            .execute_unprepared("INSERT INTO items (id, name) VALUES (1, 'first')")
            .await?;
        Ok(())
    }
}

struct SecondSeeder;

impl Seeder for SecondSeeder {
    async fn run(seed: &Seed<'_>) -> Result<(), AppErr> {
        SEED_RUNS.fetch_add(1, Ordering::SeqCst);
        seed.db()
            .await?
            .execute_unprepared("INSERT INTO tags (id, label) VALUES (1, 'second')")
            .await?;
        Ok(())
    }
}

async fn boot(url: &str) -> PluginManager {
    let repository = ConfigLoader::testing()
        .with_override("database.url", url)
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.provide_framework_state(CommandProcess).unwrap();
    manager
        .register(
            SeaOrmPlugin::new()
                .migrate::<DryRunMigrator>(MigrationLock::new("kxed.seaorm.dry_run.tests"))
                .seed::<FirstSeeder>()
                .seed::<SecondSeeder>(),
        )
        .unwrap();
    manager.boot().await.unwrap();
    manager
}

async fn run_table(ctx: &AppCtx, path: &[&str], parsed: ParsedArgs) -> Table {
    let registration = command_registrations()
        .into_iter()
        .find(|registration| registration.path == path)
        .unwrap_or_else(|| panic!("command {path:?} is registered"));
    let command = (registration.parse)(&parsed).expect("arguments parse");
    (registration.check)(&*command, ctx).await.unwrap();
    match (registration.run)(command, ctx.clone()).await.unwrap() {
        Output::Table(table) => table,
        other => panic!("expected a table from {path:?}, got {other:?}"),
    }
}

fn pairs(table: &Table) -> Vec<(String, String)> {
    table
        .rows()
        .iter()
        .map(|row| (row[0].text(), row[1].text()))
        .collect()
}

async fn table_count(ctx: &AppCtx) -> i64 {
    let db = ctx.db().unwrap();
    let stmt = Statement::from_string(
        db.get_database_backend(),
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table'",
    );
    db.query_one_raw(stmt)
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index::<i64>(0)
        .unwrap()
}

#[tokio::test]
async fn migrate_and_seed_dry_run_plan_accurately_without_mutating_sqlite() {
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("dry_run.sqlite").display()
    );
    let mut manager = boot(&url).await;
    let ctx = AppCtx::new(manager.app_state());
    let migrations = ctx.state::<SeaOrmMigrations>().unwrap();

    // 1. migrate up --dry-run（全量与 --steps 1），库里零建表
    let mut args = ParsedArgs::new();
    args.set_flag("dry_run");
    let up_all = run_table(&ctx, &["migrate", "up"], args).await;
    assert_eq!(up_all.columns(), &["action", "migration"]);
    assert_eq!(
        pairs(&up_all),
        vec![
            (
                "would_migrate".to_owned(),
                "m20261208_000001_create_items".to_owned()
            ),
            (
                "would_migrate".to_owned(),
                "m20261208_000002_create_tags".to_owned()
            ),
        ]
    );
    assert_eq!(up_all.notes(), &["dry-run: no migrations were applied"]);
    assert_eq!(table_count(&ctx).await, 0);

    let mut args = ParsedArgs::new();
    args.set_flag("dry_run");
    args.push("steps", "1");
    let up_one = run_table(&ctx, &["migrate", "up"], args).await;
    assert_eq!(
        pairs(&up_one),
        vec![(
            "would_migrate".to_owned(),
            "m20261208_000001_create_items".to_owned()
        )]
    );
    assert_eq!(table_count(&ctx).await, 0);

    // 真实执行全部迁移，再插入一行数据用于后续验证零副作用
    migrations.up(None).await.unwrap();
    ctx.db()
        .unwrap()
        .execute_unprepared("INSERT INTO items (id, name) VALUES (42, 'keep-me')")
        .await
        .unwrap();
    let tables_after_up = table_count(&ctx).await;
    assert_eq!(tables_after_up, 3); // seaql_migrations, items, tags

    // 2. migrate down --dry-run --steps 1（逆序取最近 1 条）
    let mut args = ParsedArgs::new();
    args.set_flag("dry_run");
    args.push("steps", "1");
    let down_one = run_table(&ctx, &["migrate", "down"], args).await;
    assert_eq!(down_one.columns(), &["action", "migration"]);
    assert_eq!(
        pairs(&down_one),
        vec![(
            "would_rollback".to_owned(),
            "m20261208_000002_create_tags".to_owned()
        )]
    );
    assert_eq!(
        down_one.notes(),
        &["dry-run: no migrations were rolled back"]
    );

    // 3. migrate reset --dry-run（逆序全部已执行迁移）
    let mut args = ParsedArgs::new();
    args.set_flag("dry_run");
    let reset = run_table(&ctx, &["migrate", "reset"], args).await;
    assert_eq!(
        pairs(&reset),
        vec![
            (
                "would_rollback".to_owned(),
                "m20261208_000002_create_tags".to_owned()
            ),
            (
                "would_rollback".to_owned(),
                "m20261208_000001_create_items".to_owned()
            ),
        ]
    );

    // 4. migrate refresh --dry-run --seed
    let mut args = ParsedArgs::new();
    args.set_flag("dry_run");
    args.set_flag("seed");
    let refresh = run_table(&ctx, &["migrate", "refresh"], args).await;
    assert_eq!(refresh.columns(), &["action", "name"]);
    assert_eq!(
        pairs(&refresh),
        vec![
            (
                "would_rollback".to_owned(),
                "m20261208_000002_create_tags".to_owned()
            ),
            (
                "would_rollback".to_owned(),
                "m20261208_000001_create_items".to_owned()
            ),
            (
                "would_migrate".to_owned(),
                "m20261208_000001_create_items".to_owned()
            ),
            (
                "would_migrate".to_owned(),
                "m20261208_000002_create_tags".to_owned()
            ),
            ("would_seed".to_owned(), "FirstSeeder".to_owned()),
            ("would_seed".to_owned(), "SecondSeeder".to_owned()),
        ]
    );

    // 5. migrate fresh --dry-run --seed
    let mut args = ParsedArgs::new();
    args.set_flag("dry_run");
    args.set_flag("seed");
    let fresh = run_table(&ctx, &["migrate", "fresh"], args).await;
    assert_eq!(fresh.columns(), &["action", "name"]);
    assert_eq!(
        pairs(&fresh),
        vec![
            (
                "would_migrate".to_owned(),
                "m20261208_000001_create_items".to_owned()
            ),
            (
                "would_migrate".to_owned(),
                "m20261208_000002_create_tags".to_owned()
            ),
            ("would_seed".to_owned(), "FirstSeeder".to_owned()),
            ("would_seed".to_owned(), "SecondSeeder".to_owned()),
        ]
    );
    assert!(fresh.notes()[0].contains("non-kxed_"));

    // 6. db seed --dry-run 与 --class
    let mut args = ParsedArgs::new();
    args.set_flag("dry_run");
    let seed_all = run_table(&ctx, &["db", "seed"], args).await;
    assert_eq!(seed_all.columns(), &["action", "seeder"]);
    assert_eq!(
        pairs(&seed_all),
        vec![
            ("would_seed".to_owned(), "FirstSeeder".to_owned()),
            ("would_seed".to_owned(), "SecondSeeder".to_owned()),
        ]
    );
    assert_eq!(seed_all.notes(), &["dry-run: no seeders were executed"]);

    let mut args = ParsedArgs::new();
    args.set_flag("dry_run");
    args.push("class", "SecondSeeder");
    let seed_one = run_table(&ctx, &["db", "seed"], args).await;
    assert_eq!(
        pairs(&seed_one),
        vec![("would_seed".to_owned(), "SecondSeeder".to_owned())]
    );

    // 验证所有演练命令执行后数据库状态 100% 未变更，且 seeder 从未执行
    assert_eq!(SEED_RUNS.load(Ordering::SeqCst), 0);
    assert_eq!(table_count(&ctx).await, tables_after_up);
    let statuses = migrations.status().await.unwrap();
    assert!(statuses.iter().all(|state| state.applied));
    let kept = ctx
        .db()
        .unwrap()
        .query_one_raw(Statement::from_string(
            ctx.db().unwrap().get_database_backend(),
            "SELECT name FROM items WHERE id = 42",
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index::<String>(0)
        .unwrap();
    assert_eq!(kept, "keep-me");
    manager.shutdown().await.unwrap();
}
