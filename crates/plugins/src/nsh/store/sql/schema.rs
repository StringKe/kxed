use super::NshTables;
#[cfg(feature = "seaorm-migration")]
use crate::seaorm::sea_orm::{ConnectionTrait, DbBackend, DbErr};
use crate::seaorm::sql::{execute_statements, snowflake_pk};
use crate::seaorm::SqlDialect;
use kxed_core::database::derived_index_name;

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
