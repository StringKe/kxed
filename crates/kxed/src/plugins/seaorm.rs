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
#[cfg(feature = "seaorm-migration")]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm-migration")))]
pub use kxed_plugins::seaorm::{
    app_pending_migrations, down_serialized, is_registered_plugin_migration,
    load_app_migration_models, migrate_serialized, registered_plugin_migrations, MigrationLock,
    MigrationState, NamedMigrations, PluginMigrations, RollbackError, SeaOrmMigrations,
    SerializedMigration, PRIORITY_ACCOUNTS, PRIORITY_AUDIT, PRIORITY_PLUGIN,
};
pub use kxed_plugins::seaorm::{
    audit, batch, begin_transaction, begin_transaction_with_options, bound_release,
    build_mysql_add_index_ddl, close_budget, create_table_with_options, ddl_lock_key, dialect,
    drop_index_if_exists, ensure_index, ensure_index_with_comment, ensure_tiflash_replica, fence,
    index_exists, insert_many_chunked, lock_for_ddl, lock_for_ddl_named, lock_version,
    preflight_session_statements, preflight_session_statements_with, prune_in_batches,
    query_in_chunks, reject_duplicates, render_create_index, render_create_table, schema_current,
    sea_orm, session_statements_for, tenant, tidb, transaction, transaction_for, AppCtxDatabase,
    AppCtxList, AsConnection, BackfillGuard, BackfillGuardConfig, BackfillGuardDecision,
    BackfillGuardMetrics, CancellableTransaction, ColumnCommentExt, DatabaseCapability,
    DatabaseConfig, DatabaseConnection, DatabaseConnectionName, Encrypted, ErrorCause,
    FilterColumnSpec, FilterSpecKind, Found, FoundOf, FoundWithTrashed, FoundWithTrashedOf,
    ListSpec, NamedConnection, NamedConnections, NamedSeeders, PaginateJson, PruneOptions,
    PruneReport, RangeBound, RangePartition, RollbackConfirmation, RollbackHandle, RouteBinding,
    SeaOrmPlugin, Seed, Seeder, Seeders, SessionDialect, SessionPreflightReport,
    SessionProbeResult, SessionStatement, SharedBackfillGuard, SlowStatementLevel, SortColumns,
    SqlDialect, SqliteJournalMode, TiDbMigrationTarget, TiDbSessionPresetConfig,
    TiDbSessionPresetFailurePolicy, TiDbTableOptions, TiDbTtl, TiFlashOutcome,
    TimedTransactionError, TimeoutPhase, TransactionTimeoutOptions, Translatable,
    DATABASE_CONNECTION_MISSING, DEFAULT_DUPLICATE_SAMPLE_LIMIT, DEFAULT_INSERT_CHUNK_SIZE,
    DEFAULT_MAX_SINGLE_BATCH_DURATION, DEFAULT_PRUNE_BATCH_SIZE, DEFAULT_PRUNE_PAUSE,
    DEFAULT_QUERY_IN_CHUNK_SIZE, DEFAULT_SLOW_BATCH_DURATION, DEFAULT_SLOW_BATCH_THRESHOLD,
    DEFAULT_SLOW_BATCH_WINDOW, DEFAULT_SOFT_BACKOFF, DEFAULT_TRANSACTION_CLEANUP_TIMEOUT,
    MYSQL_TIDB_SESSION_STATEMENTS,
};
