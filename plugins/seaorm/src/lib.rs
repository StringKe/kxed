//! 基于 SeaORM 的数据库连接池生命周期、迁移播种、多租户隔离、乐观锁与业务实体审计。

#![cfg_attr(docsrs, feature(doc_cfg))]

#[cfg(feature = "object-store")]
mod attachment;
pub mod audit;
mod capability;
#[cfg(feature = "migration")]
mod commands;
mod config;
mod connection;
mod ctx;
mod encrypted;
pub mod fence;
mod found;
pub mod lock_version;
#[cfg(feature = "migration")]
mod migration;
mod paginate;
mod plugin;
mod pool;
mod procedure;
mod seed;
pub mod tenant;
#[cfg(feature = "testing")]
#[cfg_attr(docsrs, doc(cfg(feature = "testing")))]
pub mod testing;

#[cfg(feature = "object-store")]
#[cfg_attr(docsrs, doc(cfg(feature = "object-store")))]
pub use attachment::Attachment;
pub use capability::DatabaseCapability;
pub use config::{DatabaseConfig, NamedConnection, SlowStatementLevel, SqliteJournalMode};
pub use connection::cause::ErrorCause;
pub use connection::dialect::dialect;
pub use connection::named::{NamedConnections, DATABASE_CONNECTION_MISSING};
#[cfg(feature = "migration")]
#[cfg_attr(docsrs, doc(cfg(feature = "migration")))]
pub use connection::named_ops::NamedMigrations;
pub use connection::named_ops::NamedSeeders;
pub use connection::startup_schema::{lock_for_ddl, schema_current};
pub use connection::transaction::transaction;
pub use connection::AsConnection;
pub use ctx::AppCtxDatabase;
pub use encrypted::Encrypted;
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
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub use paginate::fuzz_entry;
pub use paginate::{PaginateJson, SortColumns};
pub use plugin::{close_budget, SeaOrmPlugin};
pub use pool::release::bound_release;
pub use procedure::{AppCtxList, ListSpec};
pub use sea_orm;
pub use sea_orm::DatabaseConnection;
/// 业务表迁移契约 `MigratorTrait`、`MigrationTrait` 与 `SchemaManager`。
#[cfg(feature = "migration")]
#[cfg_attr(docsrs, doc(cfg(feature = "migration")))]
pub use sea_orm_migration;
pub use seed::{Seed, Seeder, Seeders};

#[cfg(test)]
mod tests;

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
mod readme_examples {}
