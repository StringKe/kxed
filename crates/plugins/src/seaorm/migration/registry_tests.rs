use crate::seaorm::connection::cause::{migration_diagnostic, redact_connection_urls};
use crate::seaorm::{
    app_pending_migrations, is_registered_plugin_migration, load_app_migration_models,
    registered_plugin_migrations, MigrationLock, PluginMigrations, SeaOrmMigrations, SeaOrmPlugin,
    PRIORITY_PLUGIN,
};
use kxed_core::plugin::{Plugin, PluginDeclaration, PluginResult, PluginRun};
use kxed_core::testing::PluginHarness;
use sea_orm::sea_query::{Alias, IntoIden};
use sea_orm::{ConnectionTrait, Database, DbBackend, DbErr, DynIden, Statement};
use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::{
    seaql_migrations, MigrationName, MigrationTrait, MigratorTrait, SchemaManager,
};

const CUSTOM_MIGRATION_TABLE: &str = "e3_shared_migrations";

struct AppTableMigration;
impl MigrationName for AppTableMigration {
    fn name(&self) -> &str {
        "m20261216_000001_app_orders"
    }
}
#[async_trait]
impl MigrationTrait for AppTableMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("CREATE TABLE IF NOT EXISTS e3_app_orders (id INTEGER PRIMARY KEY)")
            .await
            .map(drop)
    }
}

struct CustomPrefixPluginMigration;
impl MigrationName for CustomPrefixPluginMigration {
    fn name(&self) -> &str {
        "m20261216_000001_acme_domain_outbox"
    }
}
#[async_trait]
impl MigrationTrait for CustomPrefixPluginMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "CREATE TABLE IF NOT EXISTS acme_domain_outbox (id INTEGER PRIMARY KEY)",
            )
            .await
            .map(drop)
    }
}

struct FailingDdlMigration;
impl MigrationName for FailingDdlMigration {
    fn name(&self) -> &str {
        "m20261216_000099_alter_missing_table"
    }
}
#[async_trait]
impl MigrationTrait for FailingDdlMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("ALTER TABLE e3_missing_table ADD COLUMN ghost INT")
            .await
            .map(drop)
    }
}

struct DummyPrefixedPlugin;
impl Plugin for DummyPrefixedPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.after::<SeaOrmPlugin>();
        declaration.publish(PluginMigrations::new(
            "acme_domain_events",
            PRIORITY_PLUGIN,
            || vec![Box::new(CustomPrefixPluginMigration)],
        ));
    }

    async fn start(&mut self, _ctx: PluginRun) -> PluginResult {
        Ok(())
    }
}

struct SharedTableAppMigrator;
#[async_trait]
impl MigratorTrait for SharedTableAppMigrator {
    fn migration_table_name() -> DynIden {
        Alias::new(CUSTOM_MIGRATION_TABLE).into_iden()
    }

    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(AppTableMigration)]
    }

    async fn get_migration_models<C>(db: &C) -> Result<Vec<seaql_migrations::Model>, DbErr>
    where
        C: ConnectionTrait,
    {
        load_app_migration_models::<Self, _>(db).await
    }
}

#[test]
fn redact_connection_urls_strips_userinfo_without_hiding_error_text() {
    let raw =
        "1060 (42S21): Duplicate column name 'foo' via mysql://root:s3cr3t@127.0.0.1:4000/test";
    let redacted = redact_connection_urls(raw);
    assert!(redacted.contains("1060 (42S21): Duplicate column name 'foo'"));
    assert!(redacted.contains("mysql://<redacted>@127.0.0.1:4000/test"));
    assert!(!redacted.contains("s3cr3t"));
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn migration_diagnostic_preserves_database_message_and_skips_conn_errors() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let err = db
        .execute_raw(Statement::from_string(
            DbBackend::Sqlite,
            "ALTER TABLE missing_e3_tbl ADD COLUMN x INTEGER",
        ))
        .await
        .expect_err("missing table");
    let diag = migration_diagnostic(&err).expect("database diagnostic");
    assert!(diag.contains("no such table: missing_e3_tbl"), "{diag}");

    let conn_err = DbErr::Conn(sea_orm::RuntimeErr::Internal(
        "mysql://root:topsecret@127.0.0.1:4000/db".to_owned(),
    ));
    assert!(migration_diagnostic(&conn_err).is_none());
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn app_migrator_automatically_ignores_registered_plugin_migrations() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("shared.sqlite").display()
    );

    let mut running = PluginHarness::new()
        .config_override("database.url", url.as_str())
        .plugin(
            SeaOrmPlugin::new()
                .migrate::<SharedTableAppMigrator>(MigrationLock::new("kxed.e3.shared")),
        )
        .plugin(DummyPrefixedPlugin)
        .boot()
        .await
        .expect("boot with shared migration table");

    let migrations = running
        .app_state()
        .get::<SeaOrmMigrations>()
        .expect("SeaOrmMigrations");
    assert_eq!(
        migrations.plugin_migration_names(),
        vec!["m20261216_000001_acme_domain_outbox".to_owned()]
    );
    assert!(migrations.pending().await.unwrap().is_empty());

    let app_states = migrations.app_status().await.unwrap();
    assert_eq!(app_states.len(), 1);
    assert_eq!(app_states[0].name, "m20261216_000001_app_orders");
    assert!(app_states[0].applied);

    assert!(registered_plugin_migrations(CUSTOM_MIGRATION_TABLE)
        .contains("m20261216_000001_acme_domain_outbox"));
    assert!(is_registered_plugin_migration(
        CUSTOM_MIGRATION_TABLE,
        "m20261216_000001_acme_domain_outbox"
    ));

    let db = running
        .app_state()
        .get::<sea_orm::DatabaseConnection>()
        .expect("db");
    // 业务 Migrator 直接查待执行迁移与已执行模型，不会因共用元表里存在自定义前缀插件迁移而报错。
    assert!(SharedTableAppMigrator::get_pending_migrations(db.as_ref())
        .await
        .unwrap()
        .is_empty());
    assert!(
        app_pending_migrations::<SharedTableAppMigrator, _>(db.as_ref())
            .await
            .unwrap()
            .is_empty()
    );

    // 若元表中出现未登记的非插件未知迁移，仍由 sea-orm-migration 正常报错拦截。
    db.execute_unprepared(&format!(
        "INSERT INTO {CUSTOM_MIGRATION_TABLE} (version, applied_at) VALUES ('m20261216_999999_unknown_drift', 1)"
    ))
    .await
    .unwrap();
    assert!(SharedTableAppMigrator::get_pending_migrations(db.as_ref())
        .await
        .is_err());

    running.shutdown().await.expect("shutdown");
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn without_plugin_migrations_still_ignores_registered_plugin_rows_in_shared_table() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("skip.sqlite").display()
    );

    let mut first = PluginHarness::new()
        .config_override("database.url", url.as_str())
        .plugin(
            SeaOrmPlugin::new()
                .migrate::<SharedTableAppMigrator>(MigrationLock::new("kxed.e3.first")),
        )
        .plugin(DummyPrefixedPlugin)
        .boot()
        .await
        .expect("first boot");
    first.shutdown().await.expect("first shutdown");

    let mut second = PluginHarness::new()
        .config_override("database.url", url.as_str())
        .plugin(
            SeaOrmPlugin::new()
                .migrate::<SharedTableAppMigrator>(MigrationLock::new("kxed.e3.second"))
                .without_plugin_migrations(),
        )
        .plugin(DummyPrefixedPlugin)
        .boot()
        .await
        .expect("second boot without plugin migrations");
    let migrations = second
        .app_state()
        .get::<SeaOrmMigrations>()
        .expect("SeaOrmMigrations");
    assert!(migrations.pending().await.unwrap().is_empty());
    second.shutdown().await.expect("second shutdown");
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn traced_migration_failure_surfaces_on_failing_ddl() {
    struct FailingMigrator;
    #[async_trait]
    impl MigratorTrait for FailingMigrator {
        fn migrations() -> Vec<Box<dyn MigrationTrait>> {
            vec![Box::new(FailingDdlMigration)]
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("fail.sqlite").display()
    );
    let err = match PluginHarness::new()
        .config_override("database.url", url.as_str())
        .plugin(SeaOrmPlugin::new().migrate::<FailingMigrator>(MigrationLock::new("kxed.e3.fail")))
        .boot()
        .await
    {
        Ok(_) => panic!("failing migration must fail boot"),
        Err(err) => err,
    };
    assert!(
        err.to_string().contains("no such table: e3_missing_table"),
        "{err}"
    );
}

#[cfg(feature = "seaorm-mysql")]
#[tokio::test]
#[ignore = "需要设置 KXED_TEST_SEAORM_DATABASE_URL 指向真实 TiDB/MySQL 实例"]
async fn tidb_migration_diagnostic_and_shared_table_plugin_filter() {
    let url = std::env::var("KXED_TEST_SEAORM_DATABASE_URL")
        .expect("set KXED_TEST_SEAORM_DATABASE_URL to TiDB/MySQL");
    let db = Database::connect(&url).await.expect("connect TiDB");

    // 验证真实 TiDB DDL 错误诊断保留错误号与原文，而非仅有 HY000。
    let err = db
        .execute_raw(Statement::from_string(
            DbBackend::MySql,
            "ALTER TABLE e3_tidb_nonexistent_tbl_999 ADD COLUMN x INT",
        ))
        .await
        .expect_err("TiDB missing table");
    let diag = migration_diagnostic(&err).expect("TiDB diagnostic");
    assert!(diag.contains("1146"), "expected TiDB error 1146 in: {diag}");
    assert!(
        diag.contains("e3_tidb_nonexistent_tbl_999"),
        "expected table name in: {diag}"
    );

    // 清理测试表后运行真实 TiDB 共享元表 + 插件迁移过滤闭环。
    for tbl in [
        "e3_app_orders",
        "acme_domain_outbox",
        CUSTOM_MIGRATION_TABLE,
    ] {
        db.execute_unprepared(&format!("DROP TABLE IF EXISTS `{tbl}`"))
            .await
            .unwrap();
    }
    let mut running = PluginHarness::new()
        .config_override("database.url", url.as_str())
        .plugin(
            SeaOrmPlugin::new()
                .migrate::<SharedTableAppMigrator>(MigrationLock::new("kxed.e3.tidb")),
        )
        .plugin(DummyPrefixedPlugin)
        .boot()
        .await
        .expect("TiDB boot");
    let migrations = running
        .app_state()
        .get::<SeaOrmMigrations>()
        .expect("SeaOrmMigrations");
    assert!(migrations.pending().await.unwrap().is_empty());
    assert!(app_pending_migrations::<SharedTableAppMigrator, _>(&db)
        .await
        .unwrap()
        .is_empty());
    running.shutdown().await.expect("TiDB shutdown");

    for tbl in [
        "e3_app_orders",
        "acme_domain_outbox",
        CUSTOM_MIGRATION_TABLE,
    ] {
        db.execute_unprepared(&format!("DROP TABLE IF EXISTS `{tbl}`"))
            .await
            .unwrap();
    }
}
