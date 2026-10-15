//! 为 kxed 提供基于 SeaORM 的数据库 lifecycle 与业务实体审计列。

#![cfg_attr(docsrs, feature(doc_cfg))]

// 补丁只修 TLS、网络 socket 硬关闭 flush 与回池优雅关闭，SQLite 不受影响，只在网络后端要求。
#[cfg(any(feature = "postgres", feature = "mysql"))]
const _: () = sqlx_core::REQUIRES_KXED_PATCH_CRATES_IO_IN_ROOT_CARGO_TOML; // 上游 sqlx-core 没有这个常量：漏配 [patch.crates-io] 时在这里编译失败。

pub mod audit;
mod capability;
mod cause;
#[cfg(feature = "migration")]
mod commands;
mod config;
mod connect;
mod ctx;
mod dialect;
pub mod fence;
mod found;
mod health;
mod identity;
pub mod lock_version;
mod memory;
#[cfg(feature = "migration")]
mod migration;
mod named;
mod paginate;
mod plugin;
mod query_metrics;
mod relative;
mod release;
mod seed;
mod startup_schema;
pub mod tenant;
#[cfg(feature = "testing")]
#[cfg_attr(docsrs, doc(cfg(feature = "testing")))]
pub mod testing;
mod transaction;

pub use capability::DatabaseCapability;
pub use cause::ErrorCause;
pub use config::{DatabaseConfig, NamedConnection, SlowStatementLevel, SqliteJournalMode};
pub use ctx::AppCtxDatabase;
pub use dialect::dialect;
pub use found::{Found, FoundWithTrashed, RouteBinding};
pub use kxed_core::audit::SqlDialect;
pub use kxed_plugin_seaorm_macros::audit;
pub use kxed_plugin_seaorm_macros::lock_version;
pub use kxed_plugin_seaorm_macros::tenant;
#[cfg(feature = "migration")]
#[cfg_attr(docsrs, doc(cfg(feature = "migration")))]
pub use migration::{
    down_serialized, migrate_serialized, MigrationLock, MigrationState, RollbackError,
    SeaOrmMigrations, SerializedMigration,
};
pub use named::{NamedConnections, DATABASE_CONNECTION_UNKNOWN};
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub use paginate::fuzz_entry;
pub use paginate::{PaginateJson, SortColumns};
pub use plugin::{close_budget, SeaOrmPlugin};
pub use release::bound_release;
pub use sea_orm;
pub use sea_orm::DatabaseConnection;
/// 业务表迁移用的 `MigratorTrait`、`MigrationTrait` 与 `SchemaManager`，版本与 `sea_orm` 一致。
#[cfg(feature = "migration")]
#[cfg_attr(docsrs, doc(cfg(feature = "migration")))]
pub use sea_orm_migration;
pub use seed::{Seed, Seeder, Seeders};
pub use startup_schema::{lock_for_ddl, schema_current};
pub use transaction::transaction;

pub type DatabasePool = DatabaseConnection;

#[cfg(all(test, any(feature = "postgres", feature = "mysql")))]
mod backend_tests;
#[cfg(all(test, feature = "sqlite"))]
mod cause_tests;
#[cfg(all(test, any(feature = "postgres", feature = "mysql", feature = "sqlite")))]
mod config_tests;
#[cfg(all(test, feature = "sqlite"))]
mod error_tests;
#[cfg(all(test, feature = "sqlite"))]
mod fence_tests;
#[cfg(all(test, feature = "sqlite"))]
mod journal_tests;
#[cfg(all(test, feature = "sqlite"))]
mod limit_tests;
#[cfg(all(test, feature = "sqlite"))]
mod log_tests;
#[cfg(all(test, feature = "sqlite", feature = "migration"))]
mod migration_tests;
#[cfg(all(test, feature = "sqlite"))]
mod query_metrics_tests;
#[cfg(all(test, feature = "sqlite"))]
mod release_tests;
#[cfg(all(test, feature = "sqlite"))]
mod slow_statement_tests;
#[cfg(all(test, feature = "sqlite"))]
mod sqlite_tests;
#[cfg(all(test, any(feature = "postgres", feature = "mysql", feature = "sqlite")))]
mod test_metrics;
#[cfg(test)]
mod tests;

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
mod readme_examples {}
