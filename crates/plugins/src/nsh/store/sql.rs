use super::{NshStore, NshStoreFuture, NshTables};
use crate::nsh::{NshAppRelease, NshError, NshPackageRecord, NshRevocationList};
use crate::seaorm::sea_orm::{
    ConnectionTrait, DatabaseConnection, DbBackend, DbErr, QueryResult, Value,
};
use crate::seaorm::sql::{execute_statements, snowflake_pk, statement};
use crate::seaorm::{dialect, SqlDialect};
use kxed_core::database::derived_index_name;
use std::collections::BTreeMap;

/// 可选默认 SQL [`NshStore`] 实现（支持 SQLite / PostgreSQL / MySQL / TiDB，表名由 [`NshTables`] 驱动，主键统一 `SnowflakeId`）。
#[derive(Clone)]
pub struct SqlNshStore {
    db: DatabaseConnection,
    tables: NshTables,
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

pub(crate) fn create_statements(dialect: SqlDialect, tables: &NshTables) -> Vec<String> {
    let mysql = dialect.is_mysql_family();
    let (id_col, options) = snowflake_pk(dialect);
    let text_col = if mysql { "MEDIUMTEXT" } else { "TEXT" };
    let blob_col = match dialect {
        SqlDialect::MySql | SqlDialect::TiDb => "LONGBLOB",
        SqlDialect::Postgres => "BYTEA",
        SqlDialect::Sqlite => "BLOB",
    };

    let idx_pkg = derived_index_name(&tables.packages, "app_channel_build");
    let idx_rel = derived_index_name(&tables.app_releases, "app_channel_build");

    let pkg_inline = if mysql {
        format!(", UNIQUE INDEX {idx_pkg} (app_id, channel, build)")
    } else {
        String::new()
    };
    let rel_inline = if mysql {
        format!(", UNIQUE INDEX {idx_rel} (app_id, channel, build)")
    } else {
        String::new()
    };

    let mut stmts = vec![
        format!(
            "CREATE TABLE IF NOT EXISTS {} (\
                {id_col}, \
                app_id VARCHAR(128) NOT NULL, \
                channel VARCHAR(64) NOT NULL, \
                version VARCHAR(64) NOT NULL, \
                build BIGINT NOT NULL, \
                min_runtime VARCHAR(64) NOT NULL, \
                sha256 VARCHAR(64) NOT NULL, \
                size_bytes BIGINT NOT NULL, \
                file_name VARCHAR(191) NOT NULL, \
                release_key_id VARCHAR(128) NULL, \
                notes {text_col} NULL, \
                localized_notes_json {text_col} NOT NULL, \
                created_at_ms BIGINT NOT NULL\
                {pkg_inline}\
            ){options}",
            tables.packages
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {} (\
                {id_col}, \
                app_id VARCHAR(128) NOT NULL, \
                channel VARCHAR(64) NOT NULL, \
                version VARCHAR(64) NOT NULL, \
                build BIGINT NOT NULL, \
                notes {text_col} NULL, \
                localized_notes_json {text_col} NOT NULL, \
                platforms_json {text_col} NOT NULL, \
                created_at_ms BIGINT NOT NULL\
                {rel_inline}\
            ){options}",
            tables.app_releases
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {} (\
                app_id VARCHAR(128) NOT NULL PRIMARY KEY, \
                sequence BIGINT NOT NULL, \
                revoked_keys_json {text_col} NOT NULL, \
                revoked_packages_json {text_col} NOT NULL, \
                signature {text_col} NULL, \
                updated_at_ms BIGINT NOT NULL\
            ){options}",
            tables.revocations
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {} (\
                app_id VARCHAR(128) NOT NULL, \
                channel VARCHAR(64) NOT NULL, \
                file_name VARCHAR(191) NOT NULL, \
                payload {blob_col} NOT NULL, \
                PRIMARY KEY (app_id, channel, file_name)\
            ){options}",
            tables.blobs
        ),
    ];

    if !mysql {
        stmts.push(format!(
            "CREATE UNIQUE INDEX IF NOT EXISTS {idx_pkg} ON {} (app_id, channel, build)",
            tables.packages
        ));
        stmts.push(format!(
            "CREATE UNIQUE INDEX IF NOT EXISTS {idx_rel} ON {} (app_id, channel, build)",
            tables.app_releases
        ));
    }
    stmts
}

fn decode_package(row: &QueryResult) -> Result<NshPackageRecord, NshError> {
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

fn decode_release(row: &QueryResult) -> Result<NshAppRelease, NshError> {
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

fn store_err(err: DbErr) -> NshError {
    NshError::Store(err.to_string())
}

impl NshStore for SqlNshStore {
    fn put_package(&self, record: NshPackageRecord) -> NshStoreFuture<'_, ()> {
        Box::pin(async move {
            if let Some(latest) = self.latest_package(&record.app_id, &record.channel).await? {
                if record.build <= latest.build {
                    return Err(NshError::RollbackRejected {
                        app_id: record.app_id,
                        channel: record.channel,
                        attempted: record.build,
                        latest: latest.build,
                    });
                }
            }
            let backend = self.db.get_database_backend();
            let localized_json = serde_json::to_string(&record.localized_notes)
                .map_err(|err| NshError::Store(err.to_string()))?;
            let sql = format!(
                "INSERT INTO {} (id, app_id, channel, version, build, min_runtime, sha256, size_bytes, file_name, release_key_id, notes, localized_notes_json, created_at_ms) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                self.tables.packages
            );
            let values = vec![
                Value::from(record.id),
                Value::from(record.app_id),
                Value::from(record.channel),
                Value::from(record.version),
                Value::from(i64::try_from(record.build).unwrap_or(i64::MAX)),
                Value::from(record.min_runtime),
                Value::from(record.sha256),
                Value::from(i64::try_from(record.size_bytes).unwrap_or(i64::MAX)),
                Value::from(record.file_name),
                Value::from(record.release_key_id),
                Value::from(record.notes),
                Value::from(localized_json),
                Value::from(record.created_at_ms),
            ];
            self.db
                .execute_raw(statement(backend, &sql, values))
                .await
                .map_err(store_err)?;
            Ok(())
        })
    }

    fn latest_package<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
    ) -> NshStoreFuture<'a, Option<NshPackageRecord>> {
        Box::pin(async move {
            let mut rows = self.list_packages(app_id, channel, 1).await?;
            Ok(rows.pop())
        })
    }

    fn list_packages<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        limit: usize,
    ) -> NshStoreFuture<'a, Vec<NshPackageRecord>> {
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            let sql = format!(
                "SELECT id, app_id, channel, version, build, min_runtime, sha256, size_bytes, file_name, release_key_id, localized_notes_json, notes, created_at_ms \
                 FROM {} WHERE app_id = ? AND channel = ? ORDER BY build DESC LIMIT ?",
                self.tables.packages
            );
            let rows = self
                .db
                .query_all_raw(statement(
                    backend,
                    &sql,
                    vec![
                        Value::from(app_id.to_owned()),
                        Value::from(channel.to_owned()),
                        Value::from(i64::try_from(limit).unwrap_or(100)),
                    ],
                ))
                .await
                .map_err(store_err)?;
            rows.iter().map(decode_package).collect()
        })
    }

    fn put_app_release(&self, release: NshAppRelease) -> NshStoreFuture<'_, ()> {
        Box::pin(async move {
            if let Some(latest) = self
                .latest_app_release(&release.app_id, &release.channel)
                .await?
            {
                if release.build <= latest.build {
                    return Err(NshError::RollbackRejected {
                        app_id: release.app_id,
                        channel: release.channel,
                        attempted: release.build,
                        latest: latest.build,
                    });
                }
            }
            let backend = self.db.get_database_backend();
            let localized_json = serde_json::to_string(&release.localized_notes)
                .map_err(|err| NshError::Store(err.to_string()))?;
            let platforms_json = serde_json::to_string(&release.platforms)
                .map_err(|err| NshError::Store(err.to_string()))?;
            let sql = format!(
                "INSERT INTO {} (id, app_id, channel, version, build, notes, localized_notes_json, platforms_json, created_at_ms) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
                self.tables.app_releases
            );
            let values = vec![
                Value::from(release.id),
                Value::from(release.app_id),
                Value::from(release.channel),
                Value::from(release.version),
                Value::from(i64::try_from(release.build).unwrap_or(i64::MAX)),
                Value::from(release.notes),
                Value::from(localized_json),
                Value::from(platforms_json),
                Value::from(release.created_at_ms),
            ];
            self.db
                .execute_raw(statement(backend, &sql, values))
                .await
                .map_err(store_err)?;
            Ok(())
        })
    }

    fn latest_app_release<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
    ) -> NshStoreFuture<'a, Option<NshAppRelease>> {
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            let sql = format!(
                "SELECT id, app_id, channel, version, build, notes, localized_notes_json, platforms_json, created_at_ms \
                 FROM {} WHERE app_id = ? AND channel = ? ORDER BY build DESC LIMIT 1",
                self.tables.app_releases
            );
            let row = self
                .db
                .query_one_raw(statement(
                    backend,
                    &sql,
                    vec![
                        Value::from(app_id.to_owned()),
                        Value::from(channel.to_owned()),
                    ],
                ))
                .await
                .map_err(store_err)?;
            row.as_ref().map(decode_release).transpose()
        })
    }

    fn put_revocation_list(&self, list: NshRevocationList) -> NshStoreFuture<'_, ()> {
        Box::pin(async move {
            if let Some(existing) = self.latest_revocation_list(&list.app_id).await? {
                if list.sequence <= existing.sequence {
                    return Err(NshError::RevocationSequenceRejected {
                        app_id: list.app_id,
                        attempted: list.sequence,
                        latest: existing.sequence,
                    });
                }
            }
            let backend = self.db.get_database_backend();
            let keys_json = serde_json::to_string(&list.revoked_keys)
                .map_err(|err| NshError::Store(err.to_string()))?;
            let pkgs_json = serde_json::to_string(&list.revoked_packages)
                .map_err(|err| NshError::Store(err.to_string()))?;
            let sql = match backend {
                DbBackend::MySql => format!(
                    "INSERT INTO {} (app_id, sequence, revoked_keys_json, revoked_packages_json, signature, updated_at_ms) \
                     VALUES (?, ?, ?, ?, ?, ?) \
                     ON DUPLICATE KEY UPDATE sequence = VALUES(sequence), revoked_keys_json = VALUES(revoked_keys_json), \
                     revoked_packages_json = VALUES(revoked_packages_json), signature = VALUES(signature), updated_at_ms = VALUES(updated_at_ms)",
                    self.tables.revocations
                ),
                _ => format!(
                    "INSERT INTO {} (app_id, sequence, revoked_keys_json, revoked_packages_json, signature, updated_at_ms) \
                     VALUES (?, ?, ?, ?, ?, ?) \
                     ON CONFLICT (app_id) DO UPDATE SET sequence = EXCLUDED.sequence, revoked_keys_json = EXCLUDED.revoked_keys_json, \
                     revoked_packages_json = EXCLUDED.revoked_packages_json, signature = EXCLUDED.signature, updated_at_ms = EXCLUDED.updated_at_ms",
                    self.tables.revocations
                ),
            };
            self.db
                .execute_raw(statement(
                    backend,
                    &sql,
                    vec![
                        Value::from(list.app_id),
                        Value::from(i64::try_from(list.sequence).unwrap_or(i64::MAX)),
                        Value::from(keys_json),
                        Value::from(pkgs_json),
                        Value::from(list.signature),
                        Value::from(list.updated_at_ms),
                    ],
                ))
                .await
                .map_err(store_err)?;
            Ok(())
        })
    }

    fn latest_revocation_list<'a>(
        &'a self,
        app_id: &'a str,
    ) -> NshStoreFuture<'a, Option<NshRevocationList>> {
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            let sql = format!(
                "SELECT app_id, sequence, revoked_keys_json, revoked_packages_json, signature, updated_at_ms \
                 FROM {} WHERE app_id = ?",
                self.tables.revocations
            );
            let Some(row) = self
                .db
                .query_one_raw(statement(backend, &sql, vec![Value::from(app_id.to_owned())]))
                .await
                .map_err(store_err)?
            else {
                return Ok(None);
            };
            let keys_raw: String = row.try_get_by_index(2).map_err(store_err)?;
            let pkgs_raw: String = row.try_get_by_index(3).map_err(store_err)?;
            Ok(Some(NshRevocationList {
                app_id: row.try_get_by_index(0).map_err(store_err)?,
                sequence: u64::try_from(row.try_get_by_index::<i64>(1).map_err(store_err)?)
                    .unwrap_or(0),
                revoked_keys: serde_json::from_str(&keys_raw)
                    .map_err(|err| NshError::Store(err.to_string()))?,
                revoked_packages: serde_json::from_str(&pkgs_raw)
                    .map_err(|err| NshError::Store(err.to_string()))?,
                signature: row.try_get_by_index(4).map_err(store_err)?,
                updated_at_ms: row.try_get_by_index(5).map_err(store_err)?,
            }))
        })
    }

    fn put_asset_blob<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        file_name: &'a str,
        bytes: Vec<u8>,
    ) -> NshStoreFuture<'a, ()> {
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            let sql = match backend {
                DbBackend::MySql => format!(
                    "INSERT INTO {} (app_id, channel, file_name, payload) VALUES (?, ?, ?, ?) \
                     ON DUPLICATE KEY UPDATE payload = VALUES(payload)",
                    self.tables.blobs
                ),
                _ => format!(
                    "INSERT INTO {} (app_id, channel, file_name, payload) VALUES (?, ?, ?, ?) \
                     ON CONFLICT (app_id, channel, file_name) DO UPDATE SET payload = EXCLUDED.payload",
                    self.tables.blobs
                ),
            };
            self.db
                .execute_raw(statement(
                    backend,
                    &sql,
                    vec![
                        Value::from(app_id.to_owned()),
                        Value::from(channel.to_owned()),
                        Value::from(file_name.to_owned()),
                        Value::from(bytes),
                    ],
                ))
                .await
                .map_err(store_err)?;
            Ok(())
        })
    }

    fn get_asset_blob<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        file_name: &'a str,
    ) -> NshStoreFuture<'a, Option<Vec<u8>>> {
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            let sql = format!(
                "SELECT payload FROM {} WHERE app_id = ? AND channel = ? AND file_name = ?",
                self.tables.blobs
            );
            let Some(row) = self
                .db
                .query_one_raw(statement(
                    backend,
                    &sql,
                    vec![
                        Value::from(app_id.to_owned()),
                        Value::from(channel.to_owned()),
                        Value::from(file_name.to_owned()),
                    ],
                ))
                .await
                .map_err(store_err)?
            else {
                return Ok(None);
            };
            let bytes: Vec<u8> = row.try_get_by_index(0).map_err(store_err)?;
            Ok(Some(bytes))
        })
    }
}

/// 返回使用默认 `kxed_nsh_*` 表名的 SeaORM 迁移条目。
#[cfg(feature = "seaorm-migration")]
pub fn nsh_migrations() -> Vec<Box<dyn sea_orm_migration::MigrationTrait>> {
    nsh_migrations_with_tables(NshTables::default())
}

/// 返回使用自定义 [`NshTables`] 的 SeaORM 迁移条目。
#[cfg(feature = "seaorm-migration")]
pub fn nsh_migrations_with_tables(
    tables: NshTables,
) -> Vec<Box<dyn sea_orm_migration::MigrationTrait>> {
    vec![Box::new(NshSchemaMigration { tables })]
}

#[cfg(feature = "seaorm-migration")]
struct NshSchemaMigration {
    tables: NshTables,
}

#[cfg(feature = "seaorm-migration")]
impl sea_orm_migration::MigrationName for NshSchemaMigration {
    fn name(&self) -> &str {
        "m20261210_000001_kxed_nsh_tables"
    }
}

#[cfg(feature = "seaorm-migration")]
#[sea_orm_migration::async_trait::async_trait]
impl sea_orm_migration::MigrationTrait for NshSchemaMigration {
    async fn up(&self, manager: &sea_orm_migration::SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        let sql_dialect = match conn.get_database_backend() {
            DbBackend::Postgres => SqlDialect::Postgres,
            DbBackend::Sqlite => SqlDialect::Sqlite,
            DbBackend::MySql => {
                let row = conn
                    .query_one_raw(sea_orm::Statement::from_string(
                        DbBackend::MySql,
                        kxed_core::audit::MYSQL_VERSION_QUERY,
                    ))
                    .await?;
                let ver: String = row
                    .and_then(|r| r.try_get("", "version").ok())
                    .unwrap_or_default();
                SqlDialect::from_mysql_version(&ver)
            }
            _ => SqlDialect::Sqlite,
        };
        execute_statements(conn, &create_statements(sql_dialect, &self.tables)).await
    }

    async fn down(&self, manager: &sea_orm_migration::SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        for table in [
            &self.tables.blobs,
            &self.tables.revocations,
            &self.tables.app_releases,
            &self.tables.packages,
        ] {
            conn.execute_unprepared(&format!("DROP TABLE IF EXISTS {table}"))
                .await?;
        }
        Ok(())
    }
}
