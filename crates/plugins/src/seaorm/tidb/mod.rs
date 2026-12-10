//! TiDB Cloud / TiFlash 原生 DDL 与跨方言安全降级原语：
//! - [`TiDbTableOptions`]：统一声明 `utf8mb4`、`NONCLUSTERED` 主键、`SHARD_ROW_ID_BITS`、`PRE_SPLIT_REGIONS`、原生 `TTL`、`PARTITION BY RANGE` 与中文表注释，在 TiDB / MySQL / SQLite / PostgreSQL 下自动按方言裁剪。
//! - [`ensure_tiflash_replica`]：幂等执行 `ALTER TABLE SET TIFLASH REPLICA <n>` 并从 `information_schema.tiflash_replica` 读回实际生效的 `REPLICA_COUNT`（兼容 TiDB Cloud Starter / Essential，不依赖 `CLUSTER_INFO`），SQLite / MySQL / PostgreSQL 或无 TiFlash 节点的本地 TiDB 自动跳过不报错。
//! - [`ColumnCommentExt`]：跨方言列中文注释辅助，在 MySQL / TiDB 写入 `COMMENT`，在 SQLite / PostgreSQL 自动忽略。

mod options;
mod tiflash;
#[cfg(all(test, feature = "seaorm-sqlite"))]
mod tests;

pub use options::{
    render_create_table, ColumnCommentExt, RangeBound, RangePartition, TiDbTableOptions, TiDbTtl,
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
/// - `TiDb`：输出完整 TiDB 语法（`NONCLUSTERED`、`SHARD_ROW_ID_BITS`、`PRE_SPLIT_REGIONS`、`TTL`、`COMMENT`、`PARTITION BY RANGE`）。
/// - `MySql`：仅保留标准 MySQL 选项（`ENGINE`/`CHARSET`/`COLLATE`、`COMMENT`、`PARTITION BY RANGE`）。
/// - `Sqlite` / `Postgres`：安全忽略 TiDB/MySQL 专有尾缀，保证内存 SQLite 单测 100% 跑通。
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
