use super::NshTables;
use crate::delivery::SqlDeliveryStore;
#[cfg(feature = "seaorm-migration")]
use crate::delivery::delivery_migrations_with_tables;
use crate::nsh::NshError;
use crate::seaorm::sea_orm::DatabaseConnection;

/// 可选默认 SQL [`NshStore`](super::NshStore) 实现（委托 [`SqlDeliveryStore`]，保留 `kxed_nsh_*` 默认表名与 [`NshTables`] 配置）。
#[derive(Clone)]
pub struct SqlNshStore {
    pub(super) inner: SqlDeliveryStore,
    tables: NshTables,
}

impl SqlNshStore {
    /// 使用默认 `kxed_nsh_*` 表名构造。
    pub fn new(db: DatabaseConnection) -> Self {
        Self::with_tables(db, NshTables::default())
    }

    /// 使用自定义 [`NshTables`] 表名构造。
    pub fn with_tables(db: DatabaseConnection, tables: NshTables) -> Self {
        let inner = SqlDeliveryStore::with_tables(db, tables.to_delivery_tables());
        Self { inner, tables }
    }

    /// 返回当前生效的表名配置。
    pub fn tables(&self) -> &NshTables {
        &self.tables
    }

    /// 幂等建表并在存量 `kxed_nsh_*` 表上按需补齐新列。
    pub async fn ensure_schema(&self) -> Result<(), NshError> {
        self.inner.ensure_schema().await.map_err(NshError::from)
    }
}

/// 返回使用默认 `kxed_nsh_*` 表名的 SeaORM 迁移条目。
#[cfg(feature = "seaorm-migration")]
pub fn nsh_migrations() -> Vec<Box<dyn crate::seaorm::sea_orm_migration::MigrationTrait>> {
    nsh_migrations_with_tables(NshTables::default())
}

/// 返回使用自定义 [`NshTables`] 的 SeaORM 迁移条目。
#[cfg(feature = "seaorm-migration")]
pub fn nsh_migrations_with_tables(
    tables: NshTables,
) -> Vec<Box<dyn crate::seaorm::sea_orm_migration::MigrationTrait>> {
    delivery_migrations_with_tables(tables.to_delivery_tables())
}
