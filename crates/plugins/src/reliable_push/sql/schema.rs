use crate::reliable_push::tables::ReliablePushTables;
use crate::seaorm::sql::comments::{
    self, column_comment, table_comment, CommentedColumn, CommentedIndex, TableComments,
};
use crate::seaorm::sql::indexes::{self, Index};
use crate::seaorm::{dialect, lock_for_ddl_named, SqlDialect};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, TransactionTrait};
use sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};

const TOPICS_TABLE_COMMENT: &str = "可靠推送主题：每个主题维护最新序号与纪元";
const EVENTS_TABLE_COMMENT: &str = "可靠推送事件：按主题与序号顺序保存待重放事件";
const EVENTS_EXPIRY_INDEX_COMMENT: &str = "按过期时刻清理可靠推送事件";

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
    let sql_dialect = dialect(database).await?;
    if indexes::current(database, &probes, &[expiry(tables)]).await? {
        return ensure_comments(database, sql_dialect, tables).await;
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

fn expiry(tables: &ReliablePushTables) -> Index<'_> {
    Index::new(&tables.events, tables.events_expiry_index(), "expires_at")
        .with_comment(EVENTS_EXPIRY_INDEX_COMMENT)
}

pub(crate) fn create_statements(
    sql_dialect: SqlDialect,
    tables: &ReliablePushTables,
) -> Vec<String> {
    let topics_table = &tables.topics;
    let events_table = &tables.events;
    let expiry = expiry(tables);
    let options = sql_dialect.table_options();
    let c = |text| column_comment(sql_dialect, text);
    let (topic, name, epoch, payload, inline) = if sql_dialect.is_mysql_family() {
        (
            "VARCHAR(512)",
            "VARCHAR(255)",
            "VARCHAR(64)",
            "MEDIUMTEXT",
            expiry.inline(),
        )
    } else {
        ("TEXT", "TEXT", "TEXT", "TEXT", String::new())
    };
    let mut statements = vec![
        format!(
            "CREATE TABLE IF NOT EXISTS {topics_table} (
            topic {topic} NOT NULL PRIMARY KEY{},
            latest_seq BIGINT NOT NULL DEFAULT 0{},
            epoch {epoch} NOT NULL DEFAULT ''{},
            updated_at BIGINT NOT NULL{}
        ){options}{}",
            c("主题名（含命名空间前缀），主键"),
            c("该主题已分配的最大序号"),
            c("主题纪元标识，重放窗口重置时更换"),
            c("最近写入时刻，Unix 毫秒 UTC"),
            table_comment(sql_dialect, TOPICS_TABLE_COMMENT)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {events_table} (
            topic {topic} NOT NULL{},
            seq BIGINT NOT NULL{},
            name {name} NOT NULL{},
            payload {payload} NOT NULL{},
            expires_at BIGINT NOT NULL{},
            PRIMARY KEY (topic, seq){inline}
        ){options}{}",
            c("主题名"),
            c("主题内单调递增序号"),
            c("事件名称"),
            c("事件负载 JSON"),
            c("事件过期时刻，Unix 毫秒 UTC"),
            table_comment(sql_dialect, EVENTS_TABLE_COMMENT)
        ),
    ];
    if !sql_dialect.is_mysql_family() {
        statements.push(expiry.separate());
    }
    statements
}

async fn execute_create(
    connection: &impl ConnectionTrait,
    sql_dialect: SqlDialect,
    tables: &ReliablePushTables,
) -> Result<(), DbErr> {
    crate::seaorm::sql::execute_statements(connection, &create_statements(sql_dialect, tables))
        .await?;
    indexes::repair(connection, &[expiry(tables)]).await?;
    ensure_comments(connection, sql_dialect, tables).await
}

/// 为已存在的 MySQL / TiDB 可靠推送表补齐表、列与索引注释；其余方言直接返回。
async fn ensure_comments(
    connection: &impl ConnectionTrait,
    sql_dialect: SqlDialect,
    tables: &ReliablePushTables,
) -> Result<(), DbErr> {
    if !sql_dialect.is_mysql_family() {
        return Ok(());
    }
    let specs = [
        TableComments {
            table: &tables.topics,
            comment: TOPICS_TABLE_COMMENT,
            columns: vec![
                CommentedColumn {
                    name: "topic",
                    definition: "VARCHAR(512) NOT NULL".into(),
                    comment: "主题名（含命名空间前缀），主键",
                },
                CommentedColumn {
                    name: "latest_seq",
                    definition: "BIGINT NOT NULL DEFAULT 0".into(),
                    comment: "该主题已分配的最大序号",
                },
                CommentedColumn {
                    name: "epoch",
                    definition: "VARCHAR(64) NOT NULL DEFAULT ''".into(),
                    comment: "主题纪元标识，重放窗口重置时更换",
                },
                CommentedColumn {
                    name: "updated_at",
                    definition: "BIGINT NOT NULL".into(),
                    comment: "最近写入时刻，Unix 毫秒 UTC",
                },
            ],
            indexes: Vec::new(),
        },
        TableComments {
            table: &tables.events,
            comment: EVENTS_TABLE_COMMENT,
            columns: vec![
                CommentedColumn {
                    name: "topic",
                    definition: "VARCHAR(512) NOT NULL".into(),
                    comment: "主题名",
                },
                CommentedColumn {
                    name: "seq",
                    definition: "BIGINT NOT NULL".into(),
                    comment: "主题内单调递增序号",
                },
                CommentedColumn {
                    name: "name",
                    definition: "VARCHAR(255) NOT NULL".into(),
                    comment: "事件名称",
                },
                CommentedColumn {
                    name: "payload",
                    definition: "MEDIUMTEXT NOT NULL".into(),
                    comment: "事件负载 JSON",
                },
                CommentedColumn {
                    name: "expires_at",
                    definition: "BIGINT NOT NULL".into(),
                    comment: "事件过期时刻，Unix 毫秒 UTC",
                },
            ],
            indexes: vec![CommentedIndex {
                name: tables.events_expiry_index(),
                unique: false,
                columns: "expires_at",
                comment: EVENTS_EXPIRY_INDEX_COMMENT,
            }],
        },
    ];
    for spec in &specs {
        comments::ensure(connection, sql_dialect, spec).await?;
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
    let comments_name = if tables == ReliablePushTables::default() {
        "m20261220_000006_kxed_reliable_push_comments".to_owned()
    } else {
        format!("m20261220_000006_{}_comments", tables.topics)
    };
    vec![
        Box::new(ReliablePushMigration {
            tables: tables.clone(),
            migration_name,
        }),
        Box::new(ReliablePushCommentsMigration {
            tables,
            migration_name: comments_name,
        }),
    ]
}

struct ReliablePushCommentsMigration {
    tables: ReliablePushTables,
    migration_name: String,
}

impl MigrationName for ReliablePushCommentsMigration {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[sea_orm_migration::async_trait::async_trait]
impl MigrationTrait for ReliablePushCommentsMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        let sql_dialect = dialect(db).await?;
        ensure_comments(db, sql_dialect, &self.tables).await
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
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
