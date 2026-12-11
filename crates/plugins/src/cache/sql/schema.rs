use super::sorted_indexes::{ensure_sorted_sets_indexes, CacheSortedSetsIndexesMigration};
use super::unavailable;
use crate::cache::{CacheError, CacheTables};
use crate::seaorm::sql::MYSQL_OPTIONS;
use crate::seaorm::{dialect, lock_for_ddl_named, schema_current, SqlDialect};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, TransactionTrait};
use sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};

/// 结构完整时只读探测目录跳过 DDL；PostgreSQL 下通过 advisory lock 串行建表避免并发目录冲突。
pub(super) async fn migrate(
    database: &DatabaseConnection,
    tables: &CacheTables,
) -> Result<(), CacheError> {
    let entries = &tables.entries;
    let locks = &tables.locks;
    let meta = &tables.meta;
    let sorted = &tables.sorted_sets;
    let sql_dialect = dialect(database).await.map_err(unavailable)?;
    let probes = if sql_dialect.is_mysql_family() {
        [
            format!(
                "SELECT `key`, kind, value, counter, expires_at, deadline_at, generation FROM {entries} WHERE 1 = 0"
            ),
            format!("SELECT `key`, owner, expires_at FROM {locks} WHERE 1 = 0"),
            format!("SELECT namespace, generation FROM {meta} WHERE 1 = 0"),
            format!("SELECT set_key, member, score, expires_at FROM {sorted} WHERE 1 = 0"),
        ]
    } else {
        [
            format!(
                "SELECT \"key\", kind, value, counter, expires_at, deadline_at, generation FROM {entries} WHERE 1 = 0"
            ),
            format!("SELECT \"key\", owner, expires_at FROM {locks} WHERE 1 = 0"),
            format!("SELECT namespace, generation FROM {meta} WHERE 1 = 0"),
            format!("SELECT set_key, member, score, expires_at FROM {sorted} WHERE 1 = 0"),
        ]
    };
    let probe_refs: [&str; 4] = [
        probes[0].as_str(),
        probes[1].as_str(),
        probes[2].as_str(),
        probes[3].as_str(),
    ];
    let indexes = tables.index_names();
    let index_refs: [&str; 4] = [
        indexes[0].as_str(),
        indexes[1].as_str(),
        indexes[2].as_str(),
        indexes[3].as_str(),
    ];
    if schema_current(database, &probe_refs, &index_refs)
        .await
        .map_err(unavailable)?
    {
        return Ok(());
    }
    if sql_dialect == SqlDialect::Postgres {
        let transaction = database.begin().await.map_err(unavailable)?;
        lock_for_ddl_named(&transaction, "cache")
            .await
            .map_err(unavailable)?;
        execute_create(&transaction, sql_dialect, tables)
            .await
            .map_err(unavailable)?;
        transaction.commit().await.map_err(unavailable)
    } else {
        execute_create(database, sql_dialect, tables)
            .await
            .map_err(unavailable)
    }
}

pub(crate) fn create_statements(sql_dialect: SqlDialect, tables: &CacheTables) -> Vec<String> {
    let mysql = sql_dialect.is_mysql_family();
    let entries_table = &tables.entries;
    let locks_table = &tables.locks;
    let meta_table = &tables.meta;
    let sorted_table = &tables.sorted_sets;
    let entries_expiry_index = tables.entries_expiry_index();
    let locks_expiry_index = tables.locks_expiry_index();
    let sorted_rank_index = tables.sorted_rank_index();
    let sorted_expiry_index = tables.sorted_expiry_index();

    let entries = match sql_dialect {
        SqlDialect::MySql | SqlDialect::TiDb => format!(
            "CREATE TABLE IF NOT EXISTS {entries_table} (\
                `key` VARBINARY(1100) NOT NULL PRIMARY KEY, \
                kind SMALLINT NOT NULL DEFAULT 0, \
                value MEDIUMBLOB NOT NULL, \
                counter BIGINT NULL, \
                expires_at BIGINT NULL, \
                deadline_at BIGINT NULL, \
                generation BIGINT NOT NULL DEFAULT 0, \
                INDEX {entries_expiry_index} (expires_at)\
            ){MYSQL_OPTIONS}"
        ),
        SqlDialect::Postgres => format!(
            "CREATE TABLE IF NOT EXISTS {entries_table} (\
                \"key\" TEXT NOT NULL PRIMARY KEY, \
                kind SMALLINT NOT NULL DEFAULT 0, \
                value BYTEA NOT NULL, \
                counter BIGINT NULL, \
                expires_at BIGINT NULL, \
                deadline_at BIGINT NULL, \
                generation BIGINT NOT NULL DEFAULT 0\
            )"
        ),
        SqlDialect::Sqlite => format!(
            "CREATE TABLE IF NOT EXISTS {entries_table} (\
                \"key\" TEXT NOT NULL PRIMARY KEY, \
                kind SMALLINT NOT NULL DEFAULT 0, \
                value BLOB NOT NULL, \
                counter BIGINT NULL, \
                expires_at BIGINT NULL, \
                deadline_at BIGINT NULL, \
                generation BIGINT NOT NULL DEFAULT 0\
            )"
        ),
    };
    let locks = if mysql {
        format!(
            "CREATE TABLE IF NOT EXISTS {locks_table} (\
                `key` VARBINARY(1100) NOT NULL PRIMARY KEY, \
                owner VARCHAR(64) NOT NULL, \
                expires_at BIGINT NOT NULL, \
                INDEX {locks_expiry_index} (expires_at)\
            ){MYSQL_OPTIONS}"
        )
    } else {
        format!(
            "CREATE TABLE IF NOT EXISTS {locks_table} (\
                \"key\" TEXT NOT NULL PRIMARY KEY, \
                owner VARCHAR(64) NOT NULL, \
                expires_at BIGINT NOT NULL\
            )"
        )
    };
    let meta = if mysql {
        format!(
            "CREATE TABLE IF NOT EXISTS {meta_table} (\
                namespace VARCHAR(128) NOT NULL PRIMARY KEY, \
                generation BIGINT NOT NULL DEFAULT 0\
            ){MYSQL_OPTIONS}"
        )
    } else {
        format!(
            "CREATE TABLE IF NOT EXISTS {meta_table} (\
                namespace VARCHAR(128) NOT NULL PRIMARY KEY, \
                generation BIGINT NOT NULL DEFAULT 0\
            )"
        )
    };
    let sorted = if mysql {
        format!(
            "CREATE TABLE IF NOT EXISTS {sorted_table} (\
                set_key VARBINARY(512) NOT NULL, \
                member VARBINARY(512) NOT NULL, \
                score BIGINT NOT NULL, \
                expires_at BIGINT NULL, \
                PRIMARY KEY (set_key, member), \
                INDEX {sorted_rank_index} (set_key, score DESC, member ASC), \
                INDEX {sorted_expiry_index} (set_key, expires_at)\
            ){MYSQL_OPTIONS}"
        )
    } else {
        format!(
            "CREATE TABLE IF NOT EXISTS {sorted_table} (\
                set_key TEXT NOT NULL, \
                member TEXT NOT NULL, \
                score BIGINT NOT NULL, \
                expires_at BIGINT NULL, \
                PRIMARY KEY (set_key, member)\
            )"
        )
    };
    let mut statements = vec![entries, locks, meta, sorted];
    if !mysql {
        statements.push(format!(
            "CREATE INDEX IF NOT EXISTS {entries_expiry_index} ON {entries_table} (expires_at)"
        ));
        statements.push(format!(
            "CREATE INDEX IF NOT EXISTS {locks_expiry_index} ON {locks_table} (expires_at)"
        ));
        statements.push(format!(
            "CREATE INDEX IF NOT EXISTS {sorted_rank_index} ON {sorted_table} (set_key, score DESC, member ASC)"
        ));
        statements.push(format!(
            "CREATE INDEX IF NOT EXISTS {sorted_expiry_index} ON {sorted_table} (set_key, expires_at)"
        ));
    }
    statements
}

async fn execute_create(
    connection: &impl ConnectionTrait,
    sql_dialect: SqlDialect,
    tables: &CacheTables,
) -> Result<(), DbErr> {
    crate::seaorm::sql::execute_statements(connection, &create_statements(sql_dialect, tables))
        .await?;
    ensure_sorted_sets_indexes(connection, sql_dialect, tables).await
}

/// 返回默认 SQL 缓存表（`kxed_cache_entries`、`kxed_cache_locks`、`kxed_cache_meta`、`kxed_cache_sorted_sets`）的 SeaORM 迁移条目，可并入应用 `Migrator::migrations()` 统一执行。
pub fn cache_migrations() -> Vec<Box<dyn MigrationTrait>> {
    cache_migrations_unchecked(CacheTables::default())
}

/// 返回自定义 [`CacheTables`] 的 SeaORM 迁移条目。
pub fn cache_migrations_for(tables: CacheTables) -> Result<Vec<Box<dyn MigrationTrait>>, String> {
    tables.validate()?;
    Ok(cache_migrations_unchecked(tables))
}

pub(crate) fn cache_migrations_unchecked(tables: CacheTables) -> Vec<Box<dyn MigrationTrait>> {
    vec![
        Box::new(CacheTablesMigration {
            tables: tables.clone(),
        }),
        Box::new(CacheSortedSetsIndexesMigration { tables }),
    ]
}

struct CacheTablesMigration {
    tables: CacheTables,
}

impl MigrationName for CacheTablesMigration {
    fn name(&self) -> &str {
        "m20261204_000001_kxed_cache_tables"
    }
}

#[sea_orm_migration::async_trait::async_trait]
impl MigrationTrait for CacheTablesMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let sql_dialect = dialect(db).await?;
        execute_create(db, sql_dialect, &self.tables).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for table in [
            self.tables.sorted_sets.as_str(),
            self.tables.meta.as_str(),
            self.tables.locks.as_str(),
            self.tables.entries.as_str(),
        ] {
            db.execute_unprepared(&format!("DROP TABLE IF EXISTS {table}"))
                .await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::create_statements;
    use crate::cache::CacheTables;
    use crate::seaorm::SqlDialect;

    #[test]
    fn custom_prefix_derives_all_tables_and_indexes() {
        let tables = CacheTables::with_prefix("acme_").unwrap();
        for dialect in [SqlDialect::MySql, SqlDialect::Postgres, SqlDialect::Sqlite] {
            let statements = create_statements(dialect, &tables);
            assert!(statements[0].contains("acme_cache_entries"));
            assert!(statements[1].contains("acme_cache_locks"));
            assert!(statements[2].contains("acme_cache_meta"));
            assert!(statements[3].contains("acme_cache_sorted_sets"));
            assert!(
                statements.iter().all(|stmt| !stmt.contains("kxed_")),
                "unexpected kxed_ in {dialect:?}: {statements:?}"
            );
        }
    }
}
