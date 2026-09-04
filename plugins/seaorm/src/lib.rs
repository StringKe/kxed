//! 为 kxed 提供基于 SeaORM 的数据库 lifecycle。

mod config;
mod health;
mod plugin;

pub use config::DatabaseConfig;
pub use plugin::{DatabaseCapability, SeaOrmPlugin};
pub use sea_orm;
pub use sea_orm::DatabaseConnection;

pub type DatabasePool = DatabaseConnection;

#[cfg(test)]
mod tests;
