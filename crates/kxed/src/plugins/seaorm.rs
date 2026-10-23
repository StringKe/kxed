#[cfg(feature = "seaorm-migration")]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm-migration")))]
pub use kxed_plugin_seaorm::sea_orm_migration;
/// SeaORM 的 `MigrationTrait` 与 `MigratorTrait` 用 `async_trait` 声明，实现它们时写 `#[async_trait]`。
#[cfg(feature = "seaorm-migration")]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm-migration")))]
pub use kxed_plugin_seaorm::sea_orm_migration::async_trait::async_trait;
/// 测试用的 `Factory` 与 `TestDatabase`。
#[cfg(feature = "testing")]
#[cfg_attr(docsrs, doc(cfg(feature = "testing")))]
pub use kxed_plugin_seaorm::testing;
#[cfg(feature = "seaorm-object-store")]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm-object-store")))]
pub use kxed_plugin_seaorm::Attachment;
pub use kxed_plugin_seaorm::{
    audit, bound_release, close_budget, dialect, fence, lock_version, sea_orm, tenant, transaction,
    AppCtxDatabase, AsConnection, DatabaseCapability, DatabaseConfig, DatabaseConnection,
    ErrorCause, Found, FoundWithTrashed, NamedConnections, PaginateJson, RouteBinding,
    SeaOrmPlugin, Seed, Seeder, Seeders, SlowStatementLevel, SqlDialect, SqliteJournalMode,
    DATABASE_CONNECTION_MISSING,
};
#[cfg(feature = "seaorm-migration")]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm-migration")))]
pub use kxed_plugin_seaorm::{
    down_serialized, migrate_serialized, MigrationLock, MigrationState, RollbackError,
    SeaOrmMigrations, SerializedMigration,
};
