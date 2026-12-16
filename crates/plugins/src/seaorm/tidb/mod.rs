//! TiDB Cloud / TiFlash 原生 DDL 与跨方言安全降级原语。
//! 提供 [`TiDbTableOptions`] 建表选项裁剪、[`ensure_tiflash_replica`] 幂等列存副本配置与 [`ColumnCommentExt`] 列注释辅助。

mod ddl_guard;
#[cfg(test)]
mod ddl_guard_tests;
mod options;
#[cfg(all(test, feature = "seaorm-sqlite"))]
mod tests;
mod tiflash;

pub use ddl_guard::{
    build_mysql_add_index_ddl, drop_index_if_exists, ensure_index, ensure_index_with_comment,
    index_exists, reject_duplicates, DEFAULT_DUPLICATE_SAMPLE_LIMIT,
};
pub use options::{
    render_create_index, render_create_table, ColumnCommentExt, RangeBound, RangePartition,
    TiDbTableOptions, TiDbTtl,
};
pub use tiflash::{ensure_tiflash_replica, TiFlashOutcome};

use crate::seaorm::connection::dialect::detect;
use sea_orm::sea_query::TableCreateStatement;
use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbErr};

/// 统一承载直接连接（`DatabaseConnection` / `DatabaseTransaction`）与迁移管理器（`SchemaManager`），
/// 供 [`create_table_with_options`] 与 [`ensure_tiflash_replica`] 零样板直接调用。
pub trait TiDbMigrationTarget: Sync {
    type Conn: ConnectionTrait + Sync;

    fn tidb_connection(&self) -> &Self::Conn;
}

impl TiDbMigrationTarget for DatabaseConnection {
    type Conn = DatabaseConnection;

    fn tidb_connection(&self) -> &Self::Conn {
        self
    }
}

impl TiDbMigrationTarget for DatabaseTransaction {
    type Conn = DatabaseTransaction;

    fn tidb_connection(&self) -> &Self::Conn {
        self
    }
}

#[cfg(feature = "seaorm-migration")]
impl<'a> TiDbMigrationTarget for sea_orm_migration::SchemaManager<'a> {
    type Conn = sea_orm_migration::SchemaManagerConnection<'a>;

    fn tidb_connection(&self) -> &Self::Conn {
        self.get_connection()
    }
}

/// 按当前数据库连接真实方言渲染并执行带 [`TiDbTableOptions`] 的建表语句。
/// TiDB 输出完整语法，MySQL 保留标准选项，SQLite / PostgreSQL 安全忽略专有尾缀。
pub async fn create_table_with_options<T: TiDbMigrationTarget + ?Sized>(
    target: &T,
    stmt: &TableCreateStatement,
    options: &TiDbTableOptions,
) -> Result<(), DbErr> {
    let conn = target.tidb_connection();
    let dialect = detect(conn).await?;
    let sql = render_create_table(stmt, dialect, options)?;
    conn.execute_unprepared(&sql).await?;
    Ok(())
}
