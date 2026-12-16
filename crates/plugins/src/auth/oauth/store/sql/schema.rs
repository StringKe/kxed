use super::unavailable;
use crate::auth::oauth::store::{
    OAuthTables, MAX_EMAIL_BYTES, MAX_EXTERNAL_SUB_BYTES, MAX_PROVIDER_BYTES, MAX_SCOPE_BYTES,
    MAX_SUBJECT_BYTES,
};
use crate::auth::oauth::OAuthError;
use crate::auth::stateful::store::begin_detached;
use crate::seaorm::{dialect, lock_for_ddl_named, schema_current, SqlDialect};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, TransactionOptions};

/// 结构完整时只读探测目录跳过 DDL；PostgreSQL 下使用 advisory lock 串行建表或升级旧表 `scope` 列避免争锁。
pub(super) async fn migrate(
    database: &DatabaseConnection,
    tables: &OAuthTables,
) -> Result<(), OAuthError> {
    tables.validate()?;
    let external_index = tables.external_index();
    let subject_index = tables.subject_index();
    let indexes = [external_index.as_str(), subject_index.as_str()];
    if schema_current(database, &[probe(tables)], &indexes)
        .await
        .map_err(unavailable)?
    {
        return Ok(());
    }
    let sql_dialect = dialect(database).await.map_err(unavailable)?;
    if sql_dialect == SqlDialect::Postgres {
        let transaction = begin_detached(database, TransactionOptions::default())
            .await
            .map_err(|error| OAuthError::storage_unavailable(error.to_string()))?;
        let lock_key = format!("auth_oauth:{}", tables.identities);
        lock_for_ddl_named(&transaction, &lock_key)
            .await
            .map_err(unavailable)?;
        ensure_schema(&transaction, sql_dialect, tables)
            .await
            .map_err(unavailable)?;
        transaction.commit().await.map_err(unavailable)
    } else {
        ensure_schema(database, sql_dialect, tables)
            .await
            .map_err(unavailable)
    }
}

pub(crate) fn create_statements(sql_dialect: SqlDialect, tables: &OAuthTables) -> Vec<String> {
    let table = &tables.identities;
    let external_index = tables.external_index();
    let subject_index = tables.subject_index();
    let mysql = sql_dialect.is_mysql_family();
    let (id_column, options) = crate::seaorm::sql::snowflake_pk(sql_dialect);
    let inline_indexes = if mysql {
        format!(
            ", UNIQUE INDEX {external_index} (scope, provider, external_sub), INDEX {subject_index} (scope, subject)"
        )
    } else {
        String::new()
    };
    let mut statements = vec![format!(
        "CREATE TABLE IF NOT EXISTS {table} (\
            {id_column}, \
            scope VARCHAR({MAX_SCOPE_BYTES}) NOT NULL DEFAULT '', \
            provider VARCHAR({MAX_PROVIDER_BYTES}) NOT NULL, \
            external_sub VARCHAR({MAX_EXTERNAL_SUB_BYTES}) NOT NULL, \
            subject VARCHAR({MAX_SUBJECT_BYTES}) NOT NULL, \
            email VARCHAR({MAX_EMAIL_BYTES}) NULL, \
            email_verified SMALLINT NOT NULL DEFAULT 0, \
            profile TEXT NOT NULL, \
            linked_at BIGINT NOT NULL\
            {inline_indexes}\
        ){options}"
    )];
    if !mysql {
        statements.push(format!(
            "CREATE UNIQUE INDEX IF NOT EXISTS {external_index} ON {table} (scope, provider, external_sub)"
        ));
        statements.push(format!(
            "CREATE INDEX IF NOT EXISTS {subject_index} ON {table} (scope, subject)"
        ));
    }
    statements
}

async fn ensure_schema(
    connection: &impl ConnectionTrait,
    sql_dialect: SqlDialect,
    tables: &OAuthTables,
) -> Result<(), DbErr> {
    crate::seaorm::sql::execute_statements(connection, &create_statements(sql_dialect, tables))
        .await?;
    ensure_scope_column_and_indexes(connection, sql_dialect, tables).await
}

/// 存量旧表（缺 `scope` 列）幂等升级：追加 `scope VARCHAR(128) NOT NULL DEFAULT ''` 并重建复合索引。
async fn ensure_scope_column_and_indexes(
    connection: &impl ConnectionTrait,
    sql_dialect: SqlDialect,
    tables: &OAuthTables,
) -> Result<(), DbErr> {
    let table = &tables.identities;
    if connection
        .execute_unprepared(&format!("SELECT scope FROM {table} WHERE 1 = 0"))
        .await
        .is_ok()
    {
        return Ok(());
    }
    let external_index = tables.external_index();
    let subject_index = tables.subject_index();
    connection
        .execute_unprepared(&format!(
            "ALTER TABLE {table} ADD COLUMN scope VARCHAR({MAX_SCOPE_BYTES}) NOT NULL DEFAULT ''"
        ))
        .await?;
    if sql_dialect.is_mysql_family() {
        let _ = connection
            .execute_unprepared(&format!("ALTER TABLE {table} DROP INDEX {external_index}"))
            .await;
        let _ = connection
            .execute_unprepared(&format!("ALTER TABLE {table} DROP INDEX {subject_index}"))
            .await;
        connection
            .execute_unprepared(&format!(
                "ALTER TABLE {table} ADD UNIQUE INDEX {external_index} (scope, provider, external_sub)"
            ))
            .await?;
        connection
            .execute_unprepared(&format!(
                "ALTER TABLE {table} ADD INDEX {subject_index} (scope, subject)"
            ))
            .await?;
    } else {
        connection
            .execute_unprepared(&format!("DROP INDEX IF EXISTS {external_index}"))
            .await?;
        connection
            .execute_unprepared(&format!("DROP INDEX IF EXISTS {subject_index}"))
            .await?;
        connection
            .execute_unprepared(&format!(
                "CREATE UNIQUE INDEX IF NOT EXISTS {external_index} ON {table} (scope, provider, external_sub)"
            ))
            .await?;
        connection
            .execute_unprepared(&format!(
                "CREATE INDEX IF NOT EXISTS {subject_index} ON {table} (scope, subject)"
            ))
            .await?;
    }
    Ok(())
}

fn probe(tables: &OAuthTables) -> String {
    format!(
        "SELECT id, scope, provider, external_sub, subject, email, email_verified, profile, linked_at \
         FROM {} WHERE 1 = 0",
        tables.identities
    )
}

/// 返回 `kxed_oauth_identities` 的 SeaORM 迁移条目，可并入应用 `Migrator::migrations()` 与业务表在同一迁移锁下执行。
#[cfg(feature = "seaorm-migration")]
pub fn oauth_migrations() -> Vec<Box<dyn sea_orm_migration::MigrationTrait>> {
    oauth_migrations_with_tables(OAuthTables::default())
}

/// 返回自定义表名 [`OAuthTables`] 的 SeaORM 迁移条目（含存量表升级 `scope` 列的幂等迁移）。
#[cfg(feature = "seaorm-migration")]
pub fn oauth_migrations_with_tables(
    tables: OAuthTables,
) -> Vec<Box<dyn sea_orm_migration::MigrationTrait>> {
    let create_name = format!("m20261130_000001_{}", tables.identities);
    let scope_name = format!("m20261216_000002_{}_scope", tables.identities);
    vec![
        Box::new(OAuthIdentitiesTable {
            tables: tables.clone(),
            migration_name: create_name,
        }),
        Box::new(OAuthIdentitiesScopeColumn {
            tables,
            migration_name: scope_name,
        }),
    ]
}

#[cfg(feature = "seaorm-migration")]
struct OAuthIdentitiesTable {
    tables: OAuthTables,
    migration_name: String,
}

#[cfg(feature = "seaorm-migration")]
impl sea_orm_migration::MigrationName for OAuthIdentitiesTable {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[cfg(feature = "seaorm-migration")]
#[sea_orm_migration::async_trait::async_trait]
impl sea_orm_migration::MigrationTrait for OAuthIdentitiesTable {
    async fn up(&self, manager: &sea_orm_migration::SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        let sql_dialect = dialect(db).await?;
        ensure_schema(db, sql_dialect, &self.tables).await
    }

    async fn down(&self, manager: &sea_orm_migration::SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        manager
            .get_connection()
            .execute_unprepared(&format!("DROP TABLE IF EXISTS {}", self.tables.identities))
            .await?;
        Ok(())
    }
}

#[cfg(feature = "seaorm-migration")]
struct OAuthIdentitiesScopeColumn {
    tables: OAuthTables,
    migration_name: String,
}

#[cfg(feature = "seaorm-migration")]
impl sea_orm_migration::MigrationName for OAuthIdentitiesScopeColumn {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[cfg(feature = "seaorm-migration")]
#[sea_orm_migration::async_trait::async_trait]
impl sea_orm_migration::MigrationTrait for OAuthIdentitiesScopeColumn {
    async fn up(&self, manager: &sea_orm_migration::SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        let sql_dialect = dialect(db).await?;
        ensure_scope_column_and_indexes(db, sql_dialect, &self.tables).await
    }

    async fn down(&self, _manager: &sea_orm_migration::SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}
