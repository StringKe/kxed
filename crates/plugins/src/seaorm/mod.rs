//! 基于 SeaORM 的数据库连接池生命周期、迁移播种、多租户隔离、乐观锁与业务实体审计。

#[cfg(feature = "seaorm-object-store")]
mod attachment;
pub mod audit;
mod capability;
#[cfg(feature = "seaorm-migration")]
mod commands;
mod config;
mod connection;
mod ctx;
#[cfg(feature = "seaorm-migration")]
mod dry_run;
mod encrypted;
pub mod fence;
mod found;
pub mod lock_version;
#[cfg(feature = "seaorm-migration")]
mod migration;
mod paginate;
mod plugin;
mod pool;
mod procedure;
mod seed;
mod session_whitelist;
pub(crate) mod sql;
pub mod tenant;
#[cfg(feature = "testing")]
#[cfg_attr(docsrs, doc(cfg(feature = "testing")))]
pub mod testing;
pub mod tidb;
mod translatable;

#[cfg(feature = "seaorm-object-store")]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm-object-store")))]
pub use attachment::Attachment;
pub use capability::DatabaseCapability;
pub use config::{DatabaseConfig, NamedConnection, SlowStatementLevel, SqliteJournalMode};
pub use connection::cause::ErrorCause;
pub use connection::dialect::dialect;
pub use connection::named::{NamedConnections, DATABASE_CONNECTION_MISSING};
#[cfg(feature = "seaorm-migration")]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm-migration")))]
pub use connection::named_ops::NamedMigrations;
pub use connection::named_ops::NamedSeeders;
pub use connection::startup_schema::{
    ddl_lock_key, lock_for_ddl, lock_for_ddl_named, schema_current,
};
pub use connection::transaction::{begin_transaction, transaction};
pub use connection::AsConnection;
pub use ctx::AppCtxDatabase;
pub use encrypted::Encrypted;
pub use found::{
    DatabaseConnectionName, Found, FoundOf, FoundWithTrashed, FoundWithTrashedOf, RouteBinding,
};
pub use kxed_core::audit::SqlDialect;
pub use kxed_macros::audit;
pub use kxed_macros::lock_version;
pub use kxed_macros::tenant;
#[cfg(feature = "seaorm-migration")]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm-migration")))]
pub use migration::{
    app_pending_migrations, down_serialized, is_registered_plugin_migration,
    load_app_migration_models, migrate_serialized, registered_plugin_migrations, MigrationLock,
    MigrationState, PluginMigrations, RollbackError, SeaOrmMigrations, SerializedMigration,
    PRIORITY_ACCOUNTS, PRIORITY_AUDIT, PRIORITY_PLUGIN,
};
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub use paginate::fuzz_entry;
pub use paginate::{PaginateJson, SortColumns};
pub use plugin::{close_budget, SeaOrmPlugin};
#[cfg(feature = "rollups")]
pub(crate) use pool::mysql_release::TidbSnapshotDirtyGuard;
pub use pool::release::bound_release;
pub use procedure::{AppCtxList, FilterColumnSpec, FilterSpecKind, ListSpec};
pub use sea_orm;
pub use sea_orm::DatabaseConnection;
/// 业务表迁移契约 `MigratorTrait`、`MigrationTrait` 与 `SchemaManager`。
#[cfg(feature = "seaorm-migration")]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm-migration")))]
pub use sea_orm_migration;
pub use seed::{Seed, Seeder, Seeders};
pub use session_whitelist::{
    preflight_session_statements, preflight_session_statements_with, session_statements_for,
    SessionDialect, SessionPreflightReport, SessionProbeResult, SessionStatement,
    MYSQL_TIDB_SESSION_STATEMENTS,
};
#[doc(hidden)]
pub use sql::statement as sql_statement;
pub use tidb::{
    create_table_with_options, ensure_tiflash_replica, render_create_index, render_create_table,
    ColumnCommentExt, RangeBound, RangePartition, TiDbMigrationTarget, TiDbTableOptions, TiDbTtl,
    TiFlashOutcome,
};
pub use translatable::Translatable;

#[cfg(all(test, feature = "seaorm-migration"))]
mod commands_tests;
#[cfg(all(test, feature = "seaorm-sqlite"))]
mod found_tests;
#[cfg(test)]
mod session_whitelist_tests;
#[cfg(test)]
mod tests;

#[cfg(doctest)]
mod readme_examples {}
