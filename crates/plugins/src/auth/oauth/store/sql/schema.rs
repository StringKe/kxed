use super::unavailable;
use crate::auth::oauth::store::{
    MAX_EMAIL_BYTES, MAX_EXTERNAL_SUB_BYTES, MAX_PROVIDER_BYTES, MAX_SUBJECT_BYTES,
};
use crate::auth::oauth::{OAuthError, OAUTH_IDENTITIES_TABLE};
use crate::auth::stateful::store::begin_detached;
use crate::seaorm::{dialect, lock_for_ddl, schema_current, SqlDialect};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, TransactionOptions};

const EXTERNAL_INDEX: &str = "kxed_oauth_identities_external";
const SUBJECT_INDEX: &str = "kxed_oauth_identities_subject";
const INDEXES: [&str; 2] = [EXTERNAL_INDEX, SUBJECT_INDEX];
/// MySQL 使用 `utf8mb4_bin` 保证 provider 与 external_sub 按字节精确判重且区分大小写。
const MYSQL_OPTIONS: &str = " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin";
const PG_DDL_LOCK_KEY: (i32, i32) = (1803052388, 1868658024);

/// 结构完整时只读探测目录跳过 DDL；PostgreSQL 下使用 advisory lock 串行建表避免与业务写入争锁。
pub(super) async fn migrate(database: &DatabaseConnection) -> Result<(), OAuthError> {
    if schema_current(database, &[probe()], &INDEXES)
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
        lock_for_ddl(&transaction, PG_DDL_LOCK_KEY)
            .await
            .map_err(unavailable)?;
        execute_create(&transaction, sql_dialect)
            .await
            .map_err(unavailable)?;
        transaction.commit().await.map_err(unavailable)
    } else {
        execute_create(database, sql_dialect)
            .await
            .map_err(unavailable)
    }
}

pub(crate) fn create_statements(sql_dialect: SqlDialect) -> Vec<String> {
    let mysql = sql_dialect.is_mysql_family();
    let (id_column, options) = match sql_dialect {
        SqlDialect::Postgres => ("id BIGSERIAL PRIMARY KEY", ""),
        SqlDialect::Sqlite => ("id INTEGER PRIMARY KEY AUTOINCREMENT", ""),
        SqlDialect::MySql | SqlDialect::TiDb => (
            "id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY",
            MYSQL_OPTIONS,
        ),
    };
    let inline_indexes = if mysql {
        format!(
            ", UNIQUE INDEX {EXTERNAL_INDEX} (provider, external_sub), INDEX {SUBJECT_INDEX} (subject)"
        )
    } else {
        String::new()
    };
    let mut statements = vec![format!(
        "CREATE TABLE IF NOT EXISTS {OAUTH_IDENTITIES_TABLE} (\
            {id_column}, \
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
            "CREATE UNIQUE INDEX IF NOT EXISTS {EXTERNAL_INDEX} ON {OAUTH_IDENTITIES_TABLE} (provider, external_sub)"
        ));
        statements.push(format!(
            "CREATE INDEX IF NOT EXISTS {SUBJECT_INDEX} ON {OAUTH_IDENTITIES_TABLE} (subject)"
        ));
    }
    statements
}

async fn execute_create(
    connection: &impl ConnectionTrait,
    sql_dialect: SqlDialect,
) -> Result<(), DbErr> {
    for statement in create_statements(sql_dialect) {
        connection.execute_unprepared(&statement).await?;
    }
    Ok(())
}

fn probe() -> String {
    format!(
        "SELECT id, provider, external_sub, subject, email, email_verified, profile, linked_at \
         FROM {OAUTH_IDENTITIES_TABLE} WHERE 1 = 0"
    )
}

/// 返回 `kxed_oauth_identities` 的 SeaORM 迁移条目，可并入应用 `Migrator::migrations()` 与业务表在同一迁移锁下执行。
#[cfg(feature = "seaorm-migration")]
pub fn oauth_migrations() -> Vec<Box<dyn sea_orm_migration::MigrationTrait>> {
    vec![Box::new(OAuthIdentitiesTable)]
}

#[cfg(feature = "seaorm-migration")]
struct OAuthIdentitiesTable;

#[cfg(feature = "seaorm-migration")]
impl sea_orm_migration::MigrationName for OAuthIdentitiesTable {
    fn name(&self) -> &str {
        "m20261130_000001_kxed_oauth_identities"
    }
}

#[cfg(feature = "seaorm-migration")]
#[sea_orm_migration::async_trait::async_trait]
impl sea_orm_migration::MigrationTrait for OAuthIdentitiesTable {
    async fn up(&self, manager: &sea_orm_migration::SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let sql_dialect = dialect(db).await?;
        execute_create(db, sql_dialect).await
    }

    async fn down(&self, manager: &sea_orm_migration::SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(&format!("DROP TABLE IF EXISTS {OAUTH_IDENTITIES_TABLE}"))
            .await?;
        Ok(())
    }
}
