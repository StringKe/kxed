use crate::seaorm::sql::MYSQL_OPTIONS;
use crate::seaorm::{dialect, lock_for_ddl_named, schema_current, SqlDialect};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, TransactionTrait};
use sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};

pub(super) const TOPICS_TABLE: &str = "kxed_reliable_push_topics";
pub(super) const EVENTS_TABLE: &str = "kxed_reliable_push_events";

const EVENTS_EXPIRY_INDEX: &str = "kxed_reliable_push_events_expiry";
const INDEXES: [&str; 1] = [EVENTS_EXPIRY_INDEX];

/// 结构完整时只读探测目录跳过 DDL；PostgreSQL 下通过 advisory lock 串行建表避免并发目录冲突。
pub(super) async fn migrate(database: &DatabaseConnection) -> Result<(), DbErr> {
    let probes = [
        "SELECT topic, latest_seq, epoch, updated_at FROM kxed_reliable_push_topics WHERE 1 = 0",
        "SELECT topic, seq, name, payload, expires_at FROM kxed_reliable_push_events WHERE 1 = 0",
    ];
    let sql_dialect = dialect(database).await?;
    if schema_current(database, &probes, &INDEXES).await? {
        return Ok(());
    }
    if sql_dialect == SqlDialect::Postgres {
        let transaction = database.begin().await?;
        lock_for_ddl_named(&transaction, "reliable_push").await?;
        execute_create(&transaction, sql_dialect).await?;
        transaction.commit().await
    } else {
        execute_create(database, sql_dialect).await
    }
}

pub(crate) fn create_statements(sql_dialect: SqlDialect) -> Vec<String> {
    let mysql = sql_dialect.is_mysql_family();
    let topics = if mysql {
        format!(
            "CREATE TABLE IF NOT EXISTS {TOPICS_TABLE} (\
                topic VARCHAR(512) NOT NULL PRIMARY KEY, \
                latest_seq BIGINT NOT NULL DEFAULT 0, \
                epoch VARCHAR(64) NOT NULL DEFAULT '', \
                updated_at BIGINT NOT NULL\
            ){MYSQL_OPTIONS}"
        )
    } else {
        format!(
            "CREATE TABLE IF NOT EXISTS {TOPICS_TABLE} (\
                topic TEXT NOT NULL PRIMARY KEY, \
                latest_seq BIGINT NOT NULL DEFAULT 0, \
                epoch TEXT NOT NULL DEFAULT '', \
                updated_at BIGINT NOT NULL\
            )"
        )
    };
    let events = if mysql {
        format!(
            "CREATE TABLE IF NOT EXISTS {EVENTS_TABLE} (\
                topic VARCHAR(512) NOT NULL, \
                seq BIGINT NOT NULL, \
                name VARCHAR(255) NOT NULL, \
                payload MEDIUMTEXT NOT NULL, \
                expires_at BIGINT NOT NULL, \
                PRIMARY KEY (topic, seq), \
                INDEX {EVENTS_EXPIRY_INDEX} (expires_at)\
            ){MYSQL_OPTIONS}"
        )
    } else {
        format!(
            "CREATE TABLE IF NOT EXISTS {EVENTS_TABLE} (\
                topic TEXT NOT NULL, \
                seq BIGINT NOT NULL, \
                name TEXT NOT NULL, \
                payload TEXT NOT NULL, \
                expires_at BIGINT NOT NULL, \
                PRIMARY KEY (topic, seq)\
            )"
        )
    };
    let mut statements = vec![topics, events];
    if !mysql {
        statements.push(format!(
            "CREATE INDEX IF NOT EXISTS {EVENTS_EXPIRY_INDEX} ON {EVENTS_TABLE} (expires_at)"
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

/// 返回 SQL 可靠推送表（`kxed_reliable_push_topics`、`kxed_reliable_push_events`）的 SeaORM 迁移条目，可并入应用 `Migrator::migrations()` 统一执行。
pub fn reliable_push_migrations() -> Vec<Box<dyn MigrationTrait>> {
    vec![Box::new(ReliablePushTables)]
}

struct ReliablePushTables;

impl MigrationName for ReliablePushTables {
    fn name(&self) -> &str {
        "m20261204_000001_kxed_reliable_push_tables"
    }
}

#[sea_orm_migration::async_trait::async_trait]
impl MigrationTrait for ReliablePushTables {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let sql_dialect = dialect(db).await?;
        execute_create(db, sql_dialect).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for table in [EVENTS_TABLE, TOPICS_TABLE] {
            db.execute_unprepared(&format!("DROP TABLE IF EXISTS {table}"))
                .await?;
        }
        Ok(())
    }
}
