use super::DeliveryTables;
use crate::seaorm::sea_orm::{ConnectionTrait, DbBackend, DbErr, Statement, Value};
#[cfg(feature = "seaorm-migration")]
use crate::seaorm::sea_orm_migration;
use crate::seaorm::sql::{execute_statements, snowflake_pk, statement};
use crate::seaorm::SqlDialect;
use kxed_core::database::derived_index_name;

pub(crate) fn create_statements(dialect: SqlDialect, tables: &DeliveryTables) -> Vec<String> {
    let mysql = dialect.is_mysql_family();
    let (id_col, options) = snowflake_pk(dialect);
    let text_col = if mysql { "MEDIUMTEXT" } else { "TEXT" };
    let blob_col = match dialect {
        SqlDialect::MySql | SqlDialect::TiDb => "LONGBLOB",
        SqlDialect::Postgres => "BYTEA",
        SqlDialect::Sqlite => "BLOB",
    };

    let idx_bundle = derived_index_name(&tables.bundles, "app_channel_build");
    let idx_runtime = derived_index_name(&tables.runtimes, "app_channel_build");
    let idx_pack = derived_index_name(&tables.packs, "app_channel_pack_build");

    let bundle_inline = if mysql {
        format!(", UNIQUE INDEX {idx_bundle} (app_id, channel, build)")
    } else {
        String::new()
    };
    let runtime_inline = if mysql {
        format!(", UNIQUE INDEX {idx_runtime} (app_id, channel, build)")
    } else {
        String::new()
    };
    let pack_inline = if mysql {
        format!(", UNIQUE INDEX {idx_pack} (app_id, channel, pack_id, build)")
    } else {
        String::new()
    };

    let mut stmts = vec![
        format!(
            "CREATE TABLE IF NOT EXISTS {} (\
                {id_col}, \
                app_id VARCHAR(128) NOT NULL, \
                channel VARCHAR(64) NOT NULL, \
                bundle_format VARCHAR(32) NOT NULL DEFAULT 'web_bundle', \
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
                {bundle_inline}\
            ){options}",
            tables.bundles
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
                {runtime_inline}\
            ){options}",
            tables.runtimes
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {} (\
                {id_col}, \
                app_id VARCHAR(128) NOT NULL, \
                channel VARCHAR(64) NOT NULL, \
                pack_id VARCHAR(128) NOT NULL, \
                version VARCHAR(64) NOT NULL, \
                build BIGINT NOT NULL, \
                min_shell_build BIGINT NOT NULL, \
                sha256 VARCHAR(64) NOT NULL, \
                size_bytes BIGINT NOT NULL, \
                file_name VARCHAR(191) NOT NULL, \
                release_key_id VARCHAR(128) NULL, \
                entry VARCHAR(256) NULL, \
                permissions_json {text_col} NOT NULL, \
                notes {text_col} NULL, \
                created_at_ms BIGINT NOT NULL\
                {pack_inline}\
            ){options}",
            tables.packs
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {} (\
                app_id VARCHAR(128) NOT NULL PRIMARY KEY, \
                sequence BIGINT NOT NULL, \
                revoked_keys_json {text_col} NOT NULL, \
                revoked_packages_json {text_col} NOT NULL, \
                revoked_packs_json {text_col} NOT NULL, \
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
            "CREATE UNIQUE INDEX IF NOT EXISTS {idx_bundle} ON {} (app_id, channel, build)",
            tables.bundles
        ));
        stmts.push(format!(
            "CREATE UNIQUE INDEX IF NOT EXISTS {idx_runtime} ON {} (app_id, channel, build)",
            tables.runtimes
        ));
        stmts.push(format!(
            "CREATE UNIQUE INDEX IF NOT EXISTS {idx_pack} ON {} (app_id, channel, pack_id, build)",
            tables.packs
        ));
    }
    stmts
}

/// 幂等建表并在存在旧版 `kxed_nsh_*` 表结构时按需补齐 `bundle_format` 与 `revoked_packs_json` 列。
pub(crate) async fn ensure_schema_with_dialect<C: ConnectionTrait>(
    conn: &C,
    dialect: SqlDialect,
    tables: &DeliveryTables,
) -> Result<(), DbErr> {
    let stmts = create_statements(dialect, tables);
    execute_statements(conn, &stmts).await?;
    ensure_column_exists(
        conn,
        dialect,
        &tables.bundles,
        "bundle_format",
        "VARCHAR(32) NOT NULL DEFAULT 'nsh_package'",
    )
    .await?;
    let rev_packs_def = if dialect.is_mysql_family() {
        "MEDIUMTEXT NULL"
    } else {
        "TEXT NOT NULL DEFAULT '[]'"
    };
    ensure_column_exists(
        conn,
        dialect,
        &tables.revocations,
        "revoked_packs_json",
        rev_packs_def,
    )
    .await?;
    Ok(())
}

async fn ensure_column_exists<C: ConnectionTrait>(
    conn: &C,
    dialect: SqlDialect,
    table: &str,
    column: &str,
    col_def: &str,
) -> Result<(), DbErr> {
    match dialect {
        SqlDialect::Postgres => {
            let sql = format!("ALTER TABLE {table} ADD COLUMN IF NOT EXISTS {column} {col_def}");
            conn.execute_unprepared(&sql).await?;
        }
        SqlDialect::Sqlite => {
            let rows = conn
                .query_all_raw(Statement::from_string(
                    DbBackend::Sqlite,
                    format!("PRAGMA table_info({table})"),
                ))
                .await?;
            let exists = rows.iter().any(|row| {
                row.try_get_by_index::<String>(1)
                    .is_ok_and(|name| name == column)
            });
            if !exists {
                conn.execute_unprepared(&format!(
                    "ALTER TABLE {table} ADD COLUMN {column} {col_def}"
                ))
                .await?;
            }
        }
        SqlDialect::MySql | SqlDialect::TiDb => {
            let row = conn
                .query_one_raw(statement(
                    DbBackend::MySql,
                    "SELECT COUNT(*) FROM information_schema.columns WHERE table_schema = DATABASE() AND table_name = ? AND column_name = ?",
                    vec![Value::from(table.to_owned()), Value::from(column.to_owned())],
                ))
                .await?;
            let count = row
                .and_then(|r| r.try_get_by_index::<i64>(0).ok())
                .unwrap_or(0);
            if count == 0 {
                conn.execute_unprepared(&format!(
                    "ALTER TABLE {table} ADD COLUMN {column} {col_def}"
                ))
                .await?;
            }
        }
    }
    Ok(())
}

/// 返回使用默认 `kxed_delivery_*` 表名的 SeaORM 迁移条目。
#[cfg(feature = "seaorm-migration")]
pub fn delivery_migrations() -> Vec<Box<dyn sea_orm_migration::MigrationTrait>> {
    delivery_migrations_with_tables(DeliveryTables::default())
}

/// 返回使用自定义 [`DeliveryTables`] 的 SeaORM 迁移条目。
#[cfg(feature = "seaorm-migration")]
pub fn delivery_migrations_with_tables(
    tables: DeliveryTables,
) -> Vec<Box<dyn sea_orm_migration::MigrationTrait>> {
    vec![Box::new(DeliverySchemaMigration { tables })]
}

#[cfg(feature = "seaorm-migration")]
struct DeliverySchemaMigration {
    tables: DeliveryTables,
}

#[cfg(feature = "seaorm-migration")]
impl sea_orm_migration::MigrationName for DeliverySchemaMigration {
    fn name(&self) -> &str {
        "m20261214_000001_kxed_delivery_tables"
    }
}

#[cfg(feature = "seaorm-migration")]
#[sea_orm_migration::async_trait::async_trait]
impl sea_orm_migration::MigrationTrait for DeliverySchemaMigration {
    async fn up(&self, manager: &sea_orm_migration::SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        let sql_dialect = match conn.get_database_backend() {
            DbBackend::Postgres => SqlDialect::Postgres,
            DbBackend::Sqlite => SqlDialect::Sqlite,
            DbBackend::MySql => {
                let row = conn
                    .query_one_raw(Statement::from_string(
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
        ensure_schema_with_dialect(conn, sql_dialect, &self.tables).await
    }

    async fn down(&self, manager: &sea_orm_migration::SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        for table in [
            &self.tables.blobs,
            &self.tables.revocations,
            &self.tables.packs,
            &self.tables.runtimes,
            &self.tables.bundles,
        ] {
            conn.execute_unprepared(&format!("DROP TABLE IF EXISTS {table}"))
                .await?;
        }
        Ok(())
    }
}
