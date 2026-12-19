mod comments;
#[cfg(feature = "seaorm-migration")]
mod migration;
mod ops;
mod ops_blobs;
mod ops_releases;
mod schema;

#[cfg(feature = "seaorm-migration")]
pub use migration::{delivery_migrations, delivery_migrations_with_tables};
pub(crate) use schema::ensure_schema_with_dialect;

use super::DeliveryTables;
use crate::delivery::{BundleFormat, BundleRelease, DeliveryError, PackRelease, RuntimeRelease};
use crate::seaorm::dialect;
use crate::seaorm::sea_orm::{DatabaseConnection, DbErr, QueryResult};
use std::collections::BTreeMap;

/// 可选默认 SQL [`super::DeliveryStore`] 实现（支持 SQLite / PostgreSQL / MySQL / TiDB，表名由 [`DeliveryTables`] 驱动，主键统一 `SnowflakeId`）。
#[derive(Clone)]
pub struct SqlDeliveryStore {
    pub(super) db: DatabaseConnection,
    pub(super) tables: DeliveryTables,
}

impl SqlDeliveryStore {
    /// 使用默认 `kxed_delivery_*` 表名构造。
    pub fn new(db: DatabaseConnection) -> Self {
        Self {
            db,
            tables: DeliveryTables::default(),
        }
    }

    /// 使用自定义 [`DeliveryTables`] 表名构造（可传入 [`DeliveryTables::nsh_compat()`] 复用既有 `kxed_nsh_*` 物理表）。
    pub fn with_tables(db: DatabaseConnection, tables: DeliveryTables) -> Self {
        Self { db, tables }
    }

    /// 返回当前生效的表名配置。
    pub fn tables(&self) -> &DeliveryTables {
        &self.tables
    }

    /// 幂等建表并在复用存量 `kxed_nsh_*` 表时按需补齐新增列。
    pub async fn ensure_schema(&self) -> Result<(), DeliveryError> {
        let sql_dialect = dialect(&self.db)
            .await
            .map_err(|err| DeliveryError::Store(format!("detect dialect failed: {err}")))?;
        ensure_schema_with_dialect(&self.db, sql_dialect, &self.tables)
            .await
            .map_err(|err| DeliveryError::Store(format!("create delivery tables failed: {err}")))
    }
}

pub(super) fn decode_bundle(row: &QueryResult) -> Result<BundleRelease, DeliveryError> {
    let format_raw: String = row.try_get_by_index(3).map_err(store_err)?;
    let file_name: String = row.try_get_by_index(9).map_err(store_err)?;
    let bundle_format = BundleFormat::from_str_name(&format_raw).unwrap_or_else(|| {
        if file_name.ends_with(".nshpkg") {
            BundleFormat::NshPackage
        } else {
            BundleFormat::WebBundle
        }
    });
    let localized_raw: String = row.try_get_by_index(12).map_err(store_err)?;
    let localized_notes: BTreeMap<String, String> = serde_json::from_str(&localized_raw)
        .map_err(|err| DeliveryError::Store(format!("decode localized_notes: {err}")))?;
    Ok(BundleRelease {
        id: row.try_get_by_index(0).map_err(store_err)?,
        app_id: row.try_get_by_index(1).map_err(store_err)?,
        channel: row.try_get_by_index(2).map_err(store_err)?,
        bundle_format,
        version: row.try_get_by_index(4).map_err(store_err)?,
        build: u64::try_from(row.try_get_by_index::<i64>(5).map_err(store_err)?).unwrap_or(0),
        min_runtime: row.try_get_by_index(6).map_err(store_err)?,
        sha256: row.try_get_by_index(7).map_err(store_err)?,
        size_bytes: u64::try_from(row.try_get_by_index::<i64>(8).map_err(store_err)?).unwrap_or(0),
        file_name,
        release_key_id: row.try_get_by_index(10).map_err(store_err)?,
        notes: row.try_get_by_index(11).map_err(store_err)?,
        localized_notes,
        created_at_ms: row.try_get_by_index(13).map_err(store_err)?,
    })
}

pub(super) fn decode_runtime_release(row: &QueryResult) -> Result<RuntimeRelease, DeliveryError> {
    let localized_raw: String = row.try_get_by_index(6).map_err(store_err)?;
    let platforms_raw: String = row.try_get_by_index(7).map_err(store_err)?;
    Ok(RuntimeRelease {
        id: row.try_get_by_index(0).map_err(store_err)?,
        app_id: row.try_get_by_index(1).map_err(store_err)?,
        channel: row.try_get_by_index(2).map_err(store_err)?,
        version: row.try_get_by_index(3).map_err(store_err)?,
        build: u64::try_from(row.try_get_by_index::<i64>(4).map_err(store_err)?).unwrap_or(0),
        notes: row.try_get_by_index(5).map_err(store_err)?,
        localized_notes: serde_json::from_str(&localized_raw)
            .map_err(|err| DeliveryError::Store(format!("decode localized_notes: {err}")))?,
        platforms: serde_json::from_str(&platforms_raw)
            .map_err(|err| DeliveryError::Store(format!("decode platforms: {err}")))?,
        created_at_ms: row.try_get_by_index(8).map_err(store_err)?,
    })
}

pub(super) fn decode_pack(row: &QueryResult) -> Result<PackRelease, DeliveryError> {
    let permissions_raw: String = row.try_get_by_index(12).map_err(store_err)?;
    let permissions: Vec<String> = serde_json::from_str(&permissions_raw)
        .map_err(|err| DeliveryError::Store(format!("decode permissions: {err}")))?;
    Ok(PackRelease {
        id: row.try_get_by_index(0).map_err(store_err)?,
        app_id: row.try_get_by_index(1).map_err(store_err)?,
        channel: row.try_get_by_index(2).map_err(store_err)?,
        pack_id: row.try_get_by_index(3).map_err(store_err)?,
        version: row.try_get_by_index(4).map_err(store_err)?,
        build: u64::try_from(row.try_get_by_index::<i64>(5).map_err(store_err)?).unwrap_or(0),
        min_shell_build: u64::try_from(row.try_get_by_index::<i64>(6).map_err(store_err)?)
            .unwrap_or(0),
        sha256: row.try_get_by_index(7).map_err(store_err)?,
        size_bytes: u64::try_from(row.try_get_by_index::<i64>(8).map_err(store_err)?).unwrap_or(0),
        file_name: row.try_get_by_index(9).map_err(store_err)?,
        release_key_id: row.try_get_by_index(10).map_err(store_err)?,
        entry: row.try_get_by_index(11).map_err(store_err)?,
        permissions,
        notes: row.try_get_by_index(13).map_err(store_err)?,
        created_at_ms: row.try_get_by_index(14).map_err(store_err)?,
    })
}

pub(super) fn store_err(err: DbErr) -> DeliveryError {
    DeliveryError::Store(err.to_string())
}
