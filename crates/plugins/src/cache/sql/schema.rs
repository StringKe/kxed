use super::sorted_indexes::{ensure_sorted_sets_indexes, CacheSortedSetsIndexesMigration};
use super::unavailable;
use crate::cache::{CacheError, CacheTables};
use crate::seaorm::sql::indexes::{self, Index};
use crate::seaorm::{dialect, lock_for_ddl_named, SqlDialect};
use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbErr, TransactionTrait};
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
    let key = if sql_dialect.is_mysql_family() {
        "`key`"
    } else {
        r#""key""#
    };
    let probes = [
        format!("SELECT {key}, kind, value, counter, expires_at, deadline_at, generation FROM {entries} WHERE 1 = 0"),
        format!("SELECT {key}, owner, expires_at FROM {locks} WHERE 1 = 0"),
        format!("SELECT namespace, generation FROM {meta} WHERE 1 = 0"),
        format!("SELECT set_key, member, score, expires_at FROM {sorted} WHERE 1 = 0"),
    ];
    if indexes::current(database, &probes, &specs(tables, sql_dialect))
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

pub(super) fn specs(tables: &CacheTables, dialect: SqlDialect) -> [Index<'_>; 4] {
    let [entries, locks, rank, expiry] = tables.index_names(dialect);
    [
        Index::new(&tables.entries, entries, "expires_at"),
        Index::new(&tables.locks, locks, "expires_at"),
        Index::new(&tables.sorted_sets, rank, "set_key, score DESC, member ASC"),
        Index::new(&tables.sorted_sets, expiry, "set_key, expires_at"),
    ]
}

pub(crate) fn create_statements(sql_dialect: SqlDialect, tables: &CacheTables) -> Vec<String> {
    let options = sql_dialect.table_options();
    let mysql = sql_dialect.is_mysql_family();
    let (key, value, member) = match sql_dialect {
        SqlDialect::MySql | SqlDialect::TiDb => {
            ("`key` VARBINARY(1100)", "MEDIUMBLOB", "VARBINARY(512)")
        }
        SqlDialect::Postgres => (r#""key" TEXT"#, "BYTEA", "TEXT"),
        SqlDialect::Sqlite => (r#""key" TEXT"#, "BLOB", "TEXT"),
    };
    let indexes = specs(tables, sql_dialect);
    let inline = |table: &str| -> String {
        indexes
            .iter()
            .filter(|index| mysql && index.table == table)
            .map(Index::inline)
            .collect()
    };
    let mut statements = vec![
        format!(
            "CREATE TABLE IF NOT EXISTS {} (
            {key} NOT NULL PRIMARY KEY,
            kind SMALLINT NOT NULL DEFAULT 0,
            value {value} NOT NULL,
            counter BIGINT NULL,
            expires_at BIGINT NULL,
            deadline_at BIGINT NULL,
            generation BIGINT NOT NULL DEFAULT 0{}
        ){options}",
            tables.entries,
            inline(&tables.entries)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {} (
            {key} NOT NULL PRIMARY KEY,
            owner VARCHAR(64) NOT NULL,
            expires_at BIGINT NOT NULL{}
        ){options}",
            tables.locks,
            inline(&tables.locks)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {} (
            namespace VARCHAR(128) NOT NULL PRIMARY KEY,
            generation BIGINT NOT NULL DEFAULT 0
        ){options}",
            tables.meta
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {} (
            set_key {member} NOT NULL,
            member {member} NOT NULL,
            score BIGINT NOT NULL,
            expires_at BIGINT NULL,
            PRIMARY KEY (set_key, member){}
        ){options}",
            tables.sorted_sets,
            inline(&tables.sorted_sets)
        ),
    ];
    if !mysql {
        statements.extend(indexes.iter().map(Index::separate));
    }
    statements
}

async fn execute_create(
    connection: &(impl ConnectionTrait + TransactionTrait<Transaction = DatabaseTransaction>),
    sql_dialect: SqlDialect,
    tables: &CacheTables,
) -> Result<(), DbErr> {
    crate::seaorm::sql::execute_statements(connection, &create_statements(sql_dialect, tables))
        .await?;
    indexes::repair(connection, &specs(tables, sql_dialect)[..2]).await?;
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
