//! 基于 SeaORM 的数据库连接池生命周期、迁移播种、多租户隔离、乐观锁与业务实体审计。

#[cfg(feature = "seaorm-object-store")]
mod attachment;
pub mod audit;
pub mod batch;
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
pub mod lease;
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
mod trace;
mod translatable;

#[cfg(feature = "seaorm-object-store")]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm-object-store")))]
pub use attachment::Attachment;
pub use batch::{
    BackfillGuard, BackfillGuardConfig, BackfillGuardDecision, BackfillGuardMetrics,
    DEFAULT_INSERT_CHUNK_SIZE, DEFAULT_MAX_SINGLE_BATCH_DURATION, DEFAULT_PRUNE_BATCH_SIZE,
    DEFAULT_PRUNE_PAUSE, DEFAULT_QUERY_IN_CHUNK_SIZE, DEFAULT_SLOW_BATCH_DURATION,
    DEFAULT_SLOW_BATCH_THRESHOLD, DEFAULT_SLOW_BATCH_WINDOW, DEFAULT_SOFT_BACKOFF, PruneOptions,
    PruneReport, SharedBackfillGuard, insert_many_chunked, prune_in_batches, query_in_chunks,
};
pub use capability::DatabaseCapability;
pub use config::{
    AutoMigrateMode, DatabaseConfig, NamedConnection, SlowStatementLevel, SqliteJournalMode,
    TiDbSessionPresetConfig, TiDbSessionPresetFailurePolicy,
};
pub use connection::AsConnection;
pub use connection::cause::ErrorCause;
pub use connection::dialect::dialect;
pub use connection::named::{DATABASE_CONNECTION_MISSING, NamedConnections};
#[cfg(feature = "seaorm-migration")]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm-migration")))]
pub use connection::named_ops::NamedMigrations;
pub use connection::named_ops::NamedSeeders;
pub use connection::retry::{
    TxRetryConfig, is_retryable_tx_conflict, is_unique_violation, with_tx_retry,
    with_tx_retry_with_config,
};
pub use connection::startup_schema::{
    ddl_lock_key, lock_for_ddl, lock_for_ddl_named, schema_current,
};
pub use connection::transaction::{
    CancellableTransaction, DEFAULT_TRANSACTION_CLEANUP_TIMEOUT, RollbackConfirmation,
    RollbackHandle, TimedTransactionError, TimeoutPhase, TransactionTimeoutOptions,
    begin_transaction, begin_transaction_with_options, transaction, transaction_for,
};
pub use ctx::AppCtxDatabase;
pub use encrypted::Encrypted;
pub use found::{
    DatabaseConnectionName, Found, FoundOf, FoundWithTrashed, FoundWithTrashedOf, RouteBinding,
};
pub use kxed_core::audit::SqlDialect;
pub use kxed_macros::audit;
pub use kxed_macros::lock_version;
pub use kxed_macros::tenant;
pub use lease::{DEFAULT_WORKER_LEASE_TABLE, LeaseRenewer, WorkerLease, WorkerLeaseStore};
#[cfg(all(feature = "seaorm-migration", feature = "domain-events-sql"))]
pub(crate) use migration::is_startup_auto_migrate;
#[cfg(all(test, feature = "seaorm-migration", feature = "domain-events-sql"))]
pub(crate) use migration::within_startup_auto_migrate;

#[cfg(feature = "seaorm-migration")]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm-migration")))]
pub use migration::{
    MigrationLock, MigrationState, PRIORITY_ACCOUNTS, PRIORITY_AUDIT, PRIORITY_PLUGIN,
    PluginMigrations, RollbackError, SeaOrmMigrations, SerializedMigration, app_pending_migrations,
    down_serialized, is_registered_plugin_migration, load_app_migration_models, migrate_serialized,
    registered_plugin_migrations,
};
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub use paginate::fuzz_entry;
pub use paginate::{PaginateJson, SortColumns};
pub use plugin::{SeaOrmPlugin, close_budget};
pub use pool::memory::{
    ConnectionLocality, check_connection_process_local, check_database_process_local,
    connection_locality, database_is_process_local, database_locality, format_indeterminate_reason,
    is_connection_process_local,
};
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
    MYSQL_TIDB_SESSION_STATEMENTS, SessionDialect, SessionPreflightReport, SessionProbeResult,
    SessionStatement, preflight_session_statements, preflight_session_statements_with,
    session_statements_for,
};
#[doc(hidden)]
pub use sql::statement as sql_statement;
pub use tidb::{
    ColumnCommentExt, DEFAULT_DUPLICATE_SAMPLE_LIMIT, RangeBound, RangePartition,
    TiDbMigrationTarget, TiDbTableOptions, TiDbTtl, TiFlashOutcome, build_mysql_add_index_ddl,
    create_table_with_options, drop_index_if_exists, ensure_index, ensure_index_with_comment,
    ensure_tiflash_replica, index_exists, reject_duplicates, render_create_index,
    render_create_table,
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
