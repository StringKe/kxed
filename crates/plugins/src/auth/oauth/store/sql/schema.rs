use super::unavailable;
use crate::auth::oauth::store::{
    OAuthTables, MAX_EMAIL_BYTES, MAX_EXTERNAL_SUB_BYTES, MAX_PROVIDER_BYTES, MAX_SCOPE_BYTES,
    MAX_SUBJECT_BYTES,
};
use crate::auth::oauth::OAuthError;
use crate::auth::stateful::store::begin_detached;
use crate::seaorm::sql::indexes::{self, Index};
use crate::seaorm::{dialect, lock_for_ddl_named, SqlDialect};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, DbErr, TransactionOptions};

/// 结构完整时只读探测目录跳过 DDL；PostgreSQL 下使用 advisory lock 串行建表或升级旧表 `scope` 列避免争锁。
pub(super) async fn migrate(
    database: &DatabaseConnection,
    tables: &OAuthTables,
) -> Result<(), OAuthError> {
    tables.validate()?;
    if crate::seaorm::schema_current(database, &[probe(tables)], &[] as &[&str])
        .await
        .map_err(unavailable)?
        && scope_indexes(database, tables).await.map_err(unavailable)? == [ScopeIndex::Current; 2]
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

fn specs(tables: &OAuthTables) -> [Index<'_>; 2] {
    let mut external = Index::new(
        &tables.identities,
        tables.external_index(),
        "scope, provider, external_sub",
    );
    external.unique = true;
    [
        external,
        Index::new(&tables.identities, tables.subject_index(), "scope, subject"),
    ]
}

pub(crate) fn create_statements(sql_dialect: SqlDialect, tables: &OAuthTables) -> Vec<String> {
    let table = &tables.identities;
    let mysql = sql_dialect.is_mysql_family();
    let (id_column, options) = crate::seaorm::sql::snowflake_pk(sql_dialect);
    let indexes = specs(tables);
    let inline_indexes: String = indexes
        .iter()
        .filter(|_| mysql)
        .map(Index::inline)
        .collect();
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
        statements.extend(indexes.iter().map(Index::separate));
    }
    statements
}

async fn ensure_schema(
    connection: &impl ConnectionTrait,
    sql_dialect: SqlDialect,
    tables: &OAuthTables,
) -> Result<(), DbErr> {
    let ddl = create_statements(sql_dialect, tables);
    connection.execute_unprepared(&ddl[0]).await?;
    ensure_scope_column_and_indexes(connection, sql_dialect, tables).await
}

/// 存量旧表（缺 `scope` 列）幂等升级：追加 `scope VARCHAR(128) NOT NULL DEFAULT ''` 并重建复合索引。
async fn ensure_scope_column_and_indexes(
    connection: &impl ConnectionTrait,
    sql_dialect: SqlDialect,
    tables: &OAuthTables,
) -> Result<(), DbErr> {
    let table = &tables.identities;
    let indexes = specs(tables);
    let backend = connection.get_database_backend();
    let catalog = match sql_dialect {
        SqlDialect::Postgres => {
            "information_schema.columns WHERE table_schema = current_schema() AND table_name = lower(?) AND column_name = 'scope'"
        }
        SqlDialect::Sqlite => "pragma_table_info(?) WHERE name = 'scope' COLLATE NOCASE",
        _ => {
            "information_schema.columns WHERE table_schema = DATABASE() AND table_name = ? AND column_name = 'scope'"
        }
    };
    let probe = crate::seaorm::sql::statement(
        backend,
        &format!("SELECT 1 FROM {catalog}"),
        vec![table.as_str().into()],
    );
    if connection.query_one_raw(probe).await?.is_none() {
        connection
            .execute_unprepared(&format!(
            "ALTER TABLE {table} ADD COLUMN scope VARCHAR({MAX_SCOPE_BYTES}) NOT NULL DEFAULT ''"
        ))
            .await?;
    }
    for (index, state) in indexes.iter().zip(scope_indexes(connection, tables).await?) {
        if state == ScopeIndex::Legacy {
            let name = &index.name;
            let drop = if sql_dialect.is_mysql_family() {
                format!("ALTER TABLE {table} DROP INDEX {name}")
            } else {
                let schema = crate::seaorm::sql::schema_name(connection).await?;
                format!("DROP INDEX IF EXISTS {schema}.{name}")
            };
            connection.execute_unprepared(&drop).await?;
        }
    }
    indexes::ensure(connection, &indexes).await?;
    if scope_indexes(connection, tables).await? != [ScopeIndex::Current; 2] {
        return Err(DbErr::Custom("missing OAuth scope indexes".into()));
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
enum ScopeIndex {
    Missing,
    Legacy,
    Current,
}

/// 只替换旧版本的两个索引。升级可能在加列后中断，这时两个索引名都还在。
async fn scope_indexes(
    connection: &impl ConnectionTrait,
    tables: &OAuthTables,
) -> Result<[ScopeIndex; 2], DbErr> {
    let backend = connection.get_database_backend();
    let sql = match backend {
        DbBackend::Postgres => {
            "SELECT i.relname::text, a.attname::text, CASE WHEN x.indisunique THEN 'y' ELSE 'n' END \
             FROM pg_class t JOIN pg_namespace n ON n.oid = t.relnamespace \
             JOIN pg_index x ON x.indrelid = t.oid JOIN pg_class i ON i.oid = x.indexrelid \
             CROSS JOIN LATERAL unnest(x.indkey) WITH ORDINALITY AS k(num, pos) \
             LEFT JOIN pg_attribute a ON a.attrelid = t.oid AND a.attnum = k.num \
             WHERE n.nspname = current_schema() AND t.relname = lower(?) \
               AND pg_catalog.pg_table_is_visible(t.oid) AND x.indisvalid AND x.indisready \
               AND x.indpred IS NULL AND k.pos <= x.indnkeyatts \
               AND i.relname IN (lower(?), lower(?)) ORDER BY i.relname, k.pos"
        }
        DbBackend::Sqlite => {
            "SELECT i.name, c.name, CASE WHEN i.\"unique\" THEN 'y' ELSE 'n' END \
             FROM pragma_index_list(?, 'main') i JOIN pragma_index_info(i.name, 'main') c \
             WHERE i.partial = 0 AND i.name COLLATE NOCASE IN (?, ?) ORDER BY i.name, c.seqno"
        }
        _ => {
            "SELECT index_name, CASE WHEN sub_part IS NULL THEN column_name ELSE '' END, \
                    CASE WHEN non_unique = 0 THEN 'y' ELSE 'n' END \
             FROM information_schema.statistics WHERE table_schema = DATABASE() \
               AND table_name = ? AND index_name IN (?, ?) ORDER BY index_name, seq_in_index"
        }
    };
    let [external, subject] = specs(tables);
    let rows = connection
        .query_all_raw(crate::seaorm::sql::statement(
            backend,
            sql,
            vec![
                tables.identities.as_str().into(),
                external.name.as_str().into(),
                subject.name.as_str().into(),
            ],
        ))
        .await?;
    let mut columns = [Vec::new(), Vec::new()];
    for row in rows {
        let name: String = row.try_get_by_index(0)?;
        let column: String = row.try_get_by_index(1)?;
        let unique: String = row.try_get_by_index(2)?;
        let is_external = name.eq_ignore_ascii_case(&external.name);
        if is_external != (unique == "y") {
            return Err(DbErr::Custom(format!("unexpected uniqueness of {name}")));
        }
        columns[usize::from(!is_external)].push(column.to_ascii_lowercase());
    }
    let mut scoped = [ScopeIndex::Missing; 2];
    for (i, spec) in [external, subject].iter().enumerate() {
        if columns[i].is_empty() {
            continue;
        }
        let mut expected = spec.columns.split(", ");
        if expected.clone().eq(&columns[i]) {
            scoped[i] = ScopeIndex::Current;
        } else if expected.next() == Some("scope") && expected.eq(&columns[i]) {
            scoped[i] = ScopeIndex::Legacy;
        } else {
            return Err(DbErr::Custom(format!(
                "unexpected columns of {}",
                spec.name
            )));
        }
    }
    Ok(scoped)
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
