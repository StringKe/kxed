//! SQL 身份存储后端占位入口（由 SQL 存储模块填充完整实现）。

use super::IdentityTables;
use sea_orm::DatabaseConnection;

/// SQL 身份存储（支持 TiDB / MySQL 8 / PostgreSQL / SQLite）。
#[derive(Clone)]
pub struct SqlIdentityStore {
    db: DatabaseConnection,
    tables: IdentityTables,
}

impl SqlIdentityStore {
    pub fn new(db: DatabaseConnection, tables: IdentityTables) -> Self {
        Self { db, tables }
    }

    pub fn db(&self) -> &DatabaseConnection {
        &self.db
    }

    pub fn tables(&self) -> &IdentityTables {
        &self.tables
    }
}
