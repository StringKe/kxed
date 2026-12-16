#[cfg(feature = "seaorm-migration")]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm-migration")))]
pub use kxed_plugins::seaorm::sea_orm_migration;
/// SeaORM 的 `MigrationTrait` 与 `MigratorTrait` 用 `async_trait` 声明，实现它们时写 `#[async_trait]`。
#[cfg(feature = "seaorm-migration")]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm-migration")))]
pub use kxed_plugins::seaorm::sea_orm_migration::async_trait::async_trait;
/// 测试用的 `Factory` 与 `TestDatabase`。
#[cfg(feature = "testing")]
#[cfg_attr(docsrs, doc(cfg(feature = "testing")))]
pub use kxed_plugins::seaorm::testing;
#[cfg(feature = "seaorm-object-store")]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm-object-store")))]
pub use kxed_plugins::seaorm::Attachment;
pub use kxed_plugins::seaorm::{
    audit, begin_transaction, bound_release, close_budget, create_table_with_options, ddl_lock_key,
    dialect, ensure_tiflash_replica, fence, lock_for_ddl, lock_for_ddl_named, lock_version,
    preflight_session_statements, preflight_session_statements_with, render_create_index,
    render_create_table, schema_current, sea_orm, session_statements_for, tenant, tidb,
    transaction, AppCtxDatabase, AppCtxList, AsConnection, ColumnCommentExt, DatabaseCapability,
    DatabaseConfig, DatabaseConnection, DatabaseConnectionName, Encrypted, ErrorCause,
    FilterColumnSpec, FilterSpecKind, Found, FoundOf, FoundWithTrashed, FoundWithTrashedOf,
    ListSpec, NamedConnection, NamedConnections, NamedSeeders, PaginateJson, RangeBound,
    RangePartition, RouteBinding, SeaOrmPlugin, Seed, Seeder, Seeders, SessionDialect,
    SessionPreflightReport, SessionProbeResult, SessionStatement, SlowStatementLevel, SortColumns,
    SqlDialect, SqliteJournalMode, TiDbMigrationTarget, TiDbTableOptions, TiDbTtl, TiFlashOutcome,
    Translatable, DATABASE_CONNECTION_MISSING, MYSQL_TIDB_SESSION_STATEMENTS,
};
#[cfg(feature = "seaorm-migration")]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm-migration")))]
pub use kxed_plugins::seaorm::{
    app_pending_migrations, down_serialized, is_registered_plugin_migration,
    load_app_migration_models, migrate_serialized, registered_plugin_migrations, MigrationLock,
    MigrationState, NamedMigrations, PluginMigrations, RollbackError, SeaOrmMigrations,
    SerializedMigration, PRIORITY_ACCOUNTS, PRIORITY_AUDIT, PRIORITY_PLUGIN,
};
