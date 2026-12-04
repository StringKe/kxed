use super::unavailable;
use crate::cache::CacheError;
use crate::seaorm::{dialect, lock_for_ddl, schema_current, SqlDialect};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, TransactionTrait};
use sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};

pub(super) const ENTRIES_TABLE: &str = "kxed_cache_entries";
pub(super) const LOCKS_TABLE: &str = "kxed_cache_locks";
pub(super) const META_TABLE: &str = "kxed_cache_meta";
pub(super) const SORTED_TABLE: &str = "kxed_cache_sorted_sets";

const ENTRIES_EXPIRY_INDEX: &str = "kxed_cache_entries_expiry";
const LOCKS_EXPIRY_INDEX: &str = "kxed_cache_locks_expiry";
const SORTED_RANK_INDEX: &str = "kxed_cache_sorted_sets_rank";
const INDEXES: [&str; 3] = [ENTRIES_EXPIRY_INDEX, LOCKS_EXPIRY_INDEX, SORTED_RANK_INDEX];

/// MySQL 使用 `utf8mb4_bin` 保证锁 owner 与命名空间按字节精确匹配且区分大小写。
const MYSQL_OPTIONS: &str = " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin";
/// PostgreSQL 全局 DDL advisory lock 键（ASCII `"kxed"` + `"cach"`）。
const PG_DDL_LOCK_KEY: (i32, i32) = (1_803_052_388, 1_667_326_824);

/// 结构完整时只读探测目录跳过 DDL；PostgreSQL 下通过 advisory lock 串行建表避免并发目录冲突。
pub(super) async fn migrate(database: &DatabaseConnection) -> Result<(), CacheError> {
    let probes = [
        "SELECT \"key\", kind, value, counter, expires_at, deadline_at, generation FROM kxed_cache_entries WHERE 1 = 0",
        "SELECT \"key\", owner, expires_at FROM kxed_cache_locks WHERE 1 = 0",
        "SELECT namespace, generation FROM kxed_cache_meta WHERE 1 = 0",
        "SELECT set_key, member, score, expires_at FROM kxed_cache_sorted_sets WHERE 1 = 0",
    ];
    let mysql_probes = [
        "SELECT `key`, kind, value, counter, expires_at, deadline_at, generation FROM kxed_cache_entries WHERE 1 = 0",
        "SELECT `key`, owner, expires_at FROM kxed_cache_locks WHERE 1 = 0",
        "SELECT namespace, generation FROM kxed_cache_meta WHERE 1 = 0",
        "SELECT set_key, member, score, expires_at FROM kxed_cache_sorted_sets WHERE 1 = 0",
    ];
    let sql_dialect = dialect(database).await.map_err(unavailable)?;
    let probe_slice = if sql_dialect.is_mysql_family() {
        &mysql_probes[..]
    } else {
        &probes[..]
    };
    if schema_current(database, probe_slice, &INDEXES)
        .await
        .map_err(unavailable)?
    {
        return Ok(());
    }
    if sql_dialect == SqlDialect::Postgres {
        let transaction = database.begin().await.map_err(unavailable)?;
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
    let entries = match sql_dialect {
        SqlDialect::MySql | SqlDialect::TiDb => format!(
            "CREATE TABLE IF NOT EXISTS {ENTRIES_TABLE} (\
                `key` VARBINARY(1100) NOT NULL PRIMARY KEY, \
                kind SMALLINT NOT NULL DEFAULT 0, \
                value MEDIUMBLOB NOT NULL, \
                counter BIGINT NULL, \
                expires_at BIGINT NULL, \
                deadline_at BIGINT NULL, \
                generation BIGINT NOT NULL DEFAULT 0, \
                INDEX {ENTRIES_EXPIRY_INDEX} (expires_at)\
            ){MYSQL_OPTIONS}"
        ),
        SqlDialect::Postgres => format!(
            "CREATE TABLE IF NOT EXISTS {ENTRIES_TABLE} (\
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
            "CREATE TABLE IF NOT EXISTS {ENTRIES_TABLE} (\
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
            "CREATE TABLE IF NOT EXISTS {LOCKS_TABLE} (\
                `key` VARBINARY(1100) NOT NULL PRIMARY KEY, \
                owner VARCHAR(64) NOT NULL, \
                expires_at BIGINT NOT NULL, \
                INDEX {LOCKS_EXPIRY_INDEX} (expires_at)\
            ){MYSQL_OPTIONS}"
        )
    } else {
        format!(
            "CREATE TABLE IF NOT EXISTS {LOCKS_TABLE} (\
                \"key\" TEXT NOT NULL PRIMARY KEY, \
                owner VARCHAR(64) NOT NULL, \
                expires_at BIGINT NOT NULL\
            )"
        )
    };
    let meta = if mysql {
        format!(
            "CREATE TABLE IF NOT EXISTS {META_TABLE} (\
                namespace VARCHAR(128) NOT NULL PRIMARY KEY, \
                generation BIGINT NOT NULL DEFAULT 0\
            ){MYSQL_OPTIONS}"
        )
    } else {
        format!(
            "CREATE TABLE IF NOT EXISTS {META_TABLE} (\
                namespace VARCHAR(128) NOT NULL PRIMARY KEY, \
                generation BIGINT NOT NULL DEFAULT 0\
            )"
        )
    };
    let sorted = if mysql {
        format!(
            "CREATE TABLE IF NOT EXISTS {SORTED_TABLE} (\
                set_key VARBINARY(512) NOT NULL, \
                member VARBINARY(512) NOT NULL, \
                score BIGINT NOT NULL, \
                expires_at BIGINT NULL, \
                PRIMARY KEY (set_key, member), \
                INDEX {SORTED_RANK_INDEX} (set_key, score, member)\
            ){MYSQL_OPTIONS}"
        )
    } else {
        format!(
            "CREATE TABLE IF NOT EXISTS {SORTED_TABLE} (\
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
            "CREATE INDEX IF NOT EXISTS {ENTRIES_EXPIRY_INDEX} ON {ENTRIES_TABLE} (expires_at)"
        ));
        statements.push(format!(
            "CREATE INDEX IF NOT EXISTS {LOCKS_EXPIRY_INDEX} ON {LOCKS_TABLE} (expires_at)"
        ));
        statements.push(format!(
            "CREATE INDEX IF NOT EXISTS {SORTED_RANK_INDEX} ON {SORTED_TABLE} (set_key, score, member)"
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

/// 返回 SQL 缓存表（`kxed_cache_entries`、`kxed_cache_locks`、`kxed_cache_meta`、`kxed_cache_sorted_sets`）的 SeaORM 迁移条目，可并入应用 `Migrator::migrations()` 统一执行。
pub fn cache_migrations() -> Vec<Box<dyn MigrationTrait>> {
    vec![Box::new(CacheTables)]
}

struct CacheTables;

impl MigrationName for CacheTables {
    fn name(&self) -> &str {
        "m20261204_000001_kxed_cache_tables"
    }
}

#[sea_orm_migration::async_trait::async_trait]
impl MigrationTrait for CacheTables {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let sql_dialect = dialect(db).await?;
        execute_create(db, sql_dialect).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for table in [SORTED_TABLE, META_TABLE, LOCKS_TABLE, ENTRIES_TABLE] {
            db.execute_unprepared(&format!("DROP TABLE IF EXISTS {table}"))
                .await?;
        }
        Ok(())
    }
}
