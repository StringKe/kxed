use super::columns::{
    INBOX_DEDUP_UQ_COMMENT, INBOX_TABLE_COMMENT, OUTBOX_EVENT_ID_UQ_COMMENT, OUTBOX_TABLE_COMMENT,
    WATERMARK_TABLE_COMMENT, inbox_columns, outbox_columns, render_columns, watermark_columns,
};
use super::schema::specs;
use crate::domain_events::tables::DomainEventTables;
use crate::seaorm::SqlDialect;
use crate::seaorm::sea_orm::{ConnectionTrait, DbErr};
use crate::seaorm::sea_orm_migration::async_trait::async_trait;
use crate::seaorm::sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};
use crate::seaorm::sql::comments::{
    self, CommentedColumn, CommentedIndex, TableComments, column_comment, table_comment,
};
use crate::seaorm::sql::indexes::Index;

pub(super) struct DomainEventsCommentsMigration {
    migration_name: String,
    tables: DomainEventTables,
}

impl DomainEventsCommentsMigration {
    pub(super) fn new(tables: DomainEventTables) -> Self {
        let migration_name = if tables == DomainEventTables::default() {
            "m20261220_000001_kxed_domain_events_comments".to_owned()
        } else {
            format!("m20261220_000001_{}_comments", tables.outbox)
        };
        Self {
            migration_name,
            tables,
        }
    }
}

impl MigrationName for DomainEventsCommentsMigration {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[async_trait]
impl MigrationTrait for DomainEventsCommentsMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        let dialect = crate::seaorm::dialect(db).await?;
        ensure_comments(db, dialect, &self.tables).await
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}

pub(super) async fn ensure_comments(
    db: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &DomainEventTables,
) -> Result<(), DbErr> {
    if !dialect.is_mysql_family() {
        return Ok(());
    }
    for spec in comment_specs(tables) {
        comments::ensure(db, dialect, &spec).await?;
    }
    Ok(())
}

fn commented(index: &Index<'_>) -> CommentedIndex {
    CommentedIndex {
        name: index.name.clone(),
        unique: index.unique,
        columns: index.columns,
        comment: index.comment.unwrap_or_default(),
    }
}

fn comment_specs(tables: &DomainEventTables) -> Vec<TableComments<'_>> {
    let columns = |cols: Vec<(&'static str, String, &'static str)>| {
        cols.into_iter()
            .map(|(name, definition, comment)| CommentedColumn {
                name,
                definition,
                comment,
            })
            .collect::<Vec<_>>()
    };
    let unique_indexes = specs(tables);
    let [claim, owner, replay, history, partition, inbox_processed] = &unique_indexes[..] else {
        unreachable!("specs returns six indexes")
    };
    vec![
        TableComments {
            table: &tables.outbox,
            comment: OUTBOX_TABLE_COMMENT,
            columns: columns(outbox_columns(true)),
            indexes: vec![
                CommentedIndex {
                    name: tables.outbox_event_id_unique(),
                    unique: true,
                    columns: "event_id",
                    comment: OUTBOX_EVENT_ID_UQ_COMMENT,
                },
                commented(claim),
                commented(owner),
                commented(replay),
                commented(history),
                commented(partition),
            ],
        },
        TableComments {
            table: &tables.inbox,
            comment: INBOX_TABLE_COMMENT,
            columns: columns(inbox_columns()),
            indexes: vec![
                CommentedIndex {
                    name: tables.inbox_dedup_unique(),
                    unique: true,
                    columns: "consumer_group, source_service, event_id",
                    comment: INBOX_DEDUP_UQ_COMMENT,
                },
                commented(inbox_processed),
            ],
        },
        TableComments {
            table: &tables.watermark,
            comment: WATERMARK_TABLE_COMMENT,
            columns: columns(watermark_columns()),
            indexes: Vec::new(),
        },
    ]
}

/// MySQL 与 TiDB 不支持 `CREATE INDEX IF NOT EXISTS`，索引随建表语句内联。
pub(crate) fn create_statements(dialect: SqlDialect, tables: &DomainEventTables) -> Vec<String> {
    let mysql = dialect.is_mysql_family();
    let options = dialect.table_options();
    let outbox_uq_name = tables.outbox_event_id_unique();
    let outbox_unique = if mysql {
        format!(
            ", UNIQUE KEY {outbox_uq_name} (event_id){}",
            column_comment(dialect, OUTBOX_EVENT_ID_UQ_COMMENT)
        )
    } else {
        ", UNIQUE (event_id)".to_owned()
    };
    let inbox_uq_name = tables.inbox_dedup_unique();
    let inbox_unique = if mysql {
        format!(
            ", UNIQUE KEY {inbox_uq_name} (consumer_group, source_service, event_id){}",
            column_comment(dialect, INBOX_DEDUP_UQ_COMMENT)
        )
    } else {
        ", UNIQUE (consumer_group, source_service, event_id)".to_owned()
    };
    let indexes = specs(tables);
    let inline = |table: &str| -> String {
        indexes
            .iter()
            .filter(|index| mysql && index.table == table)
            .map(Index::inline)
            .collect()
    };
    let outbox = &tables.outbox;
    let inbox = &tables.inbox;
    let watermark = &tables.watermark;

    let mut statements = vec![
        format!(
            "CREATE TABLE IF NOT EXISTS {outbox} (\n    {}\n    {outbox_unique}{}\n){options}{}",
            render_columns(dialect, &outbox_columns(mysql), true),
            inline(outbox),
            table_comment(dialect, OUTBOX_TABLE_COMMENT)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {inbox} (\n    {}\n    {inbox_unique}{}\n){options}{}",
            render_columns(dialect, &inbox_columns(), true),
            inline(inbox),
            table_comment(dialect, INBOX_TABLE_COMMENT)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {watermark} (\n    {},\n    PRIMARY KEY (consumer_group, entity_key)\n){options}{}",
            render_columns(dialect, &watermark_columns(), false),
            table_comment(dialect, WATERMARK_TABLE_COMMENT)
        ),
    ];
    if !mysql {
        statements.extend(indexes.iter().map(Index::separate));
    }
    statements
}
