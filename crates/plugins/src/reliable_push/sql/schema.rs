use crate::reliable_push::tables::ReliablePushTables;
use crate::seaorm::sql::MYSQL_OPTIONS;
use crate::seaorm::{dialect, lock_for_ddl_named, schema_current, SqlDialect};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, TransactionTrait};
use sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};

/// 结构完整时只读探测目录跳过 DDL；PostgreSQL 下通过 advisory lock 串行建表避免并发目录冲突。
pub(super) async fn migrate(
    database: &DatabaseConnection,
    tables: &ReliablePushTables,
) -> Result<(), DbErr> {
    tables
        .validate()
        .map_err(|err| DbErr::Custom(err.to_string()))?;
    let probes = [
        format!(
            "SELECT topic, latest_seq, epoch, updated_at FROM {} WHERE 1 = 0",
            tables.topics
        ),
        format!(
            "SELECT topic, seq, name, payload, expires_at FROM {} WHERE 1 = 0",
            tables.events
        ),
    ];
    let expiry_index = tables.events_expiry_index();
    let indexes = [expiry_index.as_str()];
    let sql_dialect = dialect(database).await?;
    if schema_current(database, &probes, &indexes).await? {
        return Ok(());
    }
    if sql_dialect == SqlDialect::Postgres {
        let transaction = database.begin().await?;
        let lock_key = format!("reliable_push:{}", tables.topics);
        lock_for_ddl_named(&transaction, &lock_key).await?;
        execute_create(&transaction, sql_dialect, tables).await?;
        transaction.commit().await
    } else {
        execute_create(database, sql_dialect, tables).await
    }
}

pub(crate) fn create_statements(
    sql_dialect: SqlDialect,
    tables: &ReliablePushTables,
) -> Vec<String> {
    let topics_table = &tables.topics;
    let events_table = &tables.events;
    let expiry_index = tables.events_expiry_index();
    let mysql = sql_dialect.is_mysql_family();
    let topics = if mysql {
        format!(
            "CREATE TABLE IF NOT EXISTS {topics_table} (\
                topic VARCHAR(512) NOT NULL PRIMARY KEY, \
                latest_seq BIGINT NOT NULL DEFAULT 0, \
                epoch VARCHAR(64) NOT NULL DEFAULT '', \
                updated_at BIGINT NOT NULL\
            ){MYSQL_OPTIONS}"
        )
    } else {
        format!(
            "CREATE TABLE IF NOT EXISTS {topics_table} (\
                topic TEXT NOT NULL PRIMARY KEY, \
                latest_seq BIGINT NOT NULL DEFAULT 0, \
                epoch TEXT NOT NULL DEFAULT '', \
                updated_at BIGINT NOT NULL\
            )"
        )
    };
    let events = if mysql {
        format!(
            "CREATE TABLE IF NOT EXISTS {events_table} (\
                topic VARCHAR(512) NOT NULL, \
                seq BIGINT NOT NULL, \
                name VARCHAR(255) NOT NULL, \
                payload MEDIUMTEXT NOT NULL, \
                expires_at BIGINT NOT NULL, \
                PRIMARY KEY (topic, seq), \
                INDEX {expiry_index} (expires_at)\
            ){MYSQL_OPTIONS}"
        )
    } else {
        format!(
            "CREATE TABLE IF NOT EXISTS {events_table} (\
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
            "CREATE INDEX IF NOT EXISTS {expiry_index} ON {events_table} (expires_at)"
        ));
    }
    statements
}

async fn execute_create(
    connection: &impl ConnectionTrait,
    sql_dialect: SqlDialect,
    tables: &ReliablePushTables,
) -> Result<(), DbErr> {
    for statement in create_statements(sql_dialect, tables) {
        connection.execute_unprepared(&statement).await?;
    }
    Ok(())
}

/// 返回 SQL 可靠推送默认表（`kxed_reliable_push_topics`、`kxed_reliable_push_events`）的 SeaORM 迁移条目，可并入应用 `Migrator::migrations()` 统一执行。
pub fn reliable_push_migrations() -> Vec<Box<dyn MigrationTrait>> {
    reliable_push_migrations_with_tables(ReliablePushTables::default())
}

/// 返回自定义表名 [`ReliablePushTables`] 的 SeaORM 迁移条目。
pub fn reliable_push_migrations_with_tables(
    tables: ReliablePushTables,
) -> Vec<Box<dyn MigrationTrait>> {
    let migration_name = if tables == ReliablePushTables::default() {
        "m20261204_000001_kxed_reliable_push_tables".to_owned()
    } else {
        format!("m20261204_000001_{}", tables.topics)
    };
    vec![Box::new(ReliablePushMigration {
        tables,
        migration_name,
    })]
}

struct ReliablePushMigration {
    tables: ReliablePushTables,
    migration_name: String,
}

impl MigrationName for ReliablePushMigration {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[sea_orm_migration::async_trait::async_trait]
impl MigrationTrait for ReliablePushMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        let sql_dialect = dialect(db).await?;
        execute_create(db, sql_dialect, &self.tables).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        for table in [&self.tables.events, &self.tables.topics] {
            db.execute_unprepared(&format!("DROP TABLE IF EXISTS {table}"))
                .await?;
        }
        Ok(())
    }
}
