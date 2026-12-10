mod ops;
mod schema;

pub(crate) use schema::create_statements;
#[cfg(feature = "seaorm-migration")]
pub use schema::{nsh_migrations, nsh_migrations_with_tables};

use super::NshTables;
use crate::nsh::{NshAppRelease, NshError, NshPackageRecord};
use crate::seaorm::dialect;
use crate::seaorm::sea_orm::{DatabaseConnection, DbErr, QueryResult};
use crate::seaorm::sql::execute_statements;
use std::collections::BTreeMap;

/// 可选默认 SQL [`super::NshStore`] 实现（支持 SQLite / PostgreSQL / MySQL / TiDB，表名由 [`NshTables`] 驱动，主键统一 `SnowflakeId`）。
#[derive(Clone)]
pub struct SqlNshStore {
    pub(super) db: DatabaseConnection,
    pub(super) tables: NshTables,
}

impl SqlNshStore {
    /// 使用默认 `kxed_nsh_*` 表名构造。
    pub fn new(db: DatabaseConnection) -> Self {
        Self {
            db,
            tables: NshTables::default(),
        }
    }

    /// 使用自定义 [`NshTables`] 表名构造。
    pub fn with_tables(db: DatabaseConnection, tables: NshTables) -> Self {
        Self { db, tables }
    }

    /// 返回当前生效的表名配置。
    pub fn tables(&self) -> &NshTables {
        &self.tables
    }

    /// 幂等建表（单条干净 schema，无历史兼容迁移）。
    pub async fn ensure_schema(&self) -> Result<(), NshError> {
        let sql_dialect = dialect(&self.db)
            .await
            .map_err(|err| NshError::Store(format!("detect dialect failed: {err}")))?;
        let stmts = create_statements(sql_dialect, &self.tables);
        execute_statements(&self.db, &stmts)
            .await
            .map_err(|err| NshError::Store(format!("create nsh tables failed: {err}")))
    }
}

pub(super) fn decode_package(row: &QueryResult) -> Result<NshPackageRecord, NshError> {
    let localized_raw: String = row
        .try_get_by_index(10)
        .map_err(|err| NshError::Store(err.to_string()))?;
    let localized_notes: BTreeMap<String, String> = serde_json::from_str(&localized_raw)
        .map_err(|err| NshError::Store(format!("decode localized_notes: {err}")))?;
    Ok(NshPackageRecord {
        id: row.try_get_by_index(0).map_err(store_err)?,
        app_id: row.try_get_by_index(1).map_err(store_err)?,
        channel: row.try_get_by_index(2).map_err(store_err)?,
        version: row.try_get_by_index(3).map_err(store_err)?,
        build: u64::try_from(row.try_get_by_index::<i64>(4).map_err(store_err)?).unwrap_or(0),
        min_runtime: row.try_get_by_index(5).map_err(store_err)?,
        sha256: row.try_get_by_index(6).map_err(store_err)?,
        size_bytes: u64::try_from(row.try_get_by_index::<i64>(7).map_err(store_err)?).unwrap_or(0),
        file_name: row.try_get_by_index(8).map_err(store_err)?,
        release_key_id: row.try_get_by_index(9).map_err(store_err)?,
        notes: row.try_get_by_index(11).map_err(store_err)?,
        localized_notes,
        created_at_ms: row.try_get_by_index(12).map_err(store_err)?,
    })
}

pub(super) fn decode_release(row: &QueryResult) -> Result<NshAppRelease, NshError> {
    let localized_raw: String = row.try_get_by_index(6).map_err(store_err)?;
    let platforms_raw: String = row.try_get_by_index(7).map_err(store_err)?;
    Ok(NshAppRelease {
        id: row.try_get_by_index(0).map_err(store_err)?,
        app_id: row.try_get_by_index(1).map_err(store_err)?,
        channel: row.try_get_by_index(2).map_err(store_err)?,
        version: row.try_get_by_index(3).map_err(store_err)?,
        build: u64::try_from(row.try_get_by_index::<i64>(4).map_err(store_err)?).unwrap_or(0),
        notes: row.try_get_by_index(5).map_err(store_err)?,
        localized_notes: serde_json::from_str(&localized_raw)
            .map_err(|err| NshError::Store(format!("decode localized_notes: {err}")))?,
        platforms: serde_json::from_str(&platforms_raw)
            .map_err(|err| NshError::Store(format!("decode platforms: {err}")))?,
        created_at_ms: row.try_get_by_index(8).map_err(store_err)?,
    })
}

pub(super) fn store_err(err: DbErr) -> NshError {
    NshError::Store(err.to_string())
}
