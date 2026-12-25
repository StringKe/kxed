use super::comments::{
    DEAD_LETTER_TABLE_COMMENT, NOTIFICATIONS_TABLE_COMMENT, OUTBOX_TABLE_COMMENT,
};
use super::{NotifyStore, NotifyTables};
use crate::notify::{MAX_RECIPIENT_ID_BYTES, MAX_RECIPIENT_KIND_BYTES, NotifyError};
use crate::seaorm::SqlDialect;
use crate::seaorm::sea_orm::{ConnectionTrait, DbErr};
use crate::seaorm::sea_orm_migration::async_trait::async_trait;
use crate::seaorm::sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};
use crate::seaorm::sql::comments::{column_comment, table_comment};
use crate::seaorm::sql::indexes::{self, Index};

fn recipient_columns(dialect: SqlDialect) -> String {
    format!(
        "recipient_kind VARCHAR({MAX_RECIPIENT_KIND_BYTES}) NOT NULL{}, \
         recipient_id VARCHAR({MAX_RECIPIENT_ID_BYTES}) NOT NULL{}",
        column_comment(dialect, "收件人类型（如 user、email）"),
        column_comment(dialect, "收件人标识")
    )
}

impl NotifyStore {
    /// 站内信、outbox 与死信三张表的迁移（使用默认表名）。应用把它们并进自己的 `Migrator::migrations()` 最前面，与业务表在同一把迁移锁下执行：`SeaOrmPlugin::new().migrate::<Migrator>(lock)`。
    /// `down` 删除三张表连同其中的通知，只在这些数据可以丢弃的库上回滚。
    pub fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        migrations_unchecked(NotifyTables::default())
    }

    /// 按自定义 [`NotifyTables`] 生成三张表的迁移。
    pub fn migrations_for(
        tables: NotifyTables,
    ) -> Result<Vec<Box<dyn MigrationTrait>>, NotifyError> {
        tables.validate()?;
        Ok(migrations_unchecked(tables))
    }
}

pub(super) fn migrations_unchecked(tables: NotifyTables) -> Vec<Box<dyn MigrationTrait>> {
    let suffix = tables.migration_name_suffix();
    let tables_name = match &suffix {
        Some(tag) => format!("m20261013_000001_kxed_notify_tables_{tag}"),
        None => "m20261013_000001_kxed_notify_tables".to_owned(),
    };
    let index_name = match &suffix {
        Some(tag) => format!("m20261211_000001_kxed_notify_unread_index_{tag}"),
        None => "m20261211_000001_kxed_notify_unread_index".to_owned(),
    };
    let comments_name = match &suffix {
        Some(tag) => format!("m20261220_000005_kxed_notify_comments_{tag}"),
        None => "m20261220_000005_kxed_notify_comments".to_owned(),
    };
    vec![
        Box::new(NotifyTablesMigration {
            tables: tables.clone(),
            migration_name: tables_name,
        }),
        Box::new(NotifyUnreadIndexMigration {
            tables: tables.clone(),
            migration_name: index_name,
        }),
        Box::new(super::comments::NotifyCommentsMigration {
            tables,
            migration_name: comments_name,
        }),
    ]
}

struct NotifyTablesMigration {
    tables: NotifyTables,
    migration_name: String,
}

impl MigrationName for NotifyTablesMigration {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[async_trait]
impl MigrationTrait for NotifyTablesMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let dialect = crate::seaorm::dialect(db).await?;
        super::comments::ensure_tables(db, dialect, &self.tables).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for table in [
            self.tables.dead_letter.as_str(),
            self.tables.outbox.as_str(),
            self.tables.notifications.as_str(),
        ] {
            db.execute_unprepared(&format!("DROP TABLE IF EXISTS {table}"))
                .await?;
        }
        Ok(())
    }
}

struct NotifyUnreadIndexMigration {
    tables: NotifyTables,
    migration_name: String,
}

impl MigrationName for NotifyUnreadIndexMigration {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[async_trait]
impl MigrationTrait for NotifyUnreadIndexMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        recreate_unread_index(manager, &self.tables, true).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        recreate_unread_index(manager, &self.tables, false).await
    }
}

async fn recreate_unread_index(
    manager: &SchemaManager<'_>,
    tables: &NotifyTables,
    upgrade: bool,
) -> Result<(), DbErr> {
    let db = manager.get_connection();
    let dialect = crate::seaorm::dialect(db).await?;
    let [_, mut unread, ..] = tables.indexes(dialect);
    let old = "recipient_kind, recipient_id, read_at";
    let previous = if upgrade {
        old
    } else {
        std::mem::replace(&mut unread.columns, old)
    };
    if dialect.is_mysql_family() {
        return replace_unread(db, &unread, previous, None).await;
    }
    let (tx, schema) = indexes::begin_change(db, unread.table).await?;
    replace_unread(&tx, &unread, previous, Some(&schema)).await?;
    tx.commit().await
}

async fn replace_unread(
    db: &impl ConnectionTrait,
    index: &Index<'_>,
    previous: &str,
    schema: Option<&str>,
) -> Result<(), DbErr> {
    let table = index.table;
    let name = &index.name;
    let actual = indexes::key_columns(db, index).await?;
    if indexes::matches_columns(db, &actual, index.columns) {
        return Ok(());
    }
    let conflict = || DbErr::Custom(format!("unexpected index {name} on {table}"));
    if indexes::matches_columns(db, &actual, previous) {
        let sql = if let Some(schema) = schema {
            format!("DROP INDEX {schema}.{name}")
        } else {
            db.execute_unprepared(&format!(
                "SELECT {} FROM {table} WHERE 1 = 0",
                index.columns
            ))
            .await?;
            format!("DROP INDEX {name} ON {table}")
        };
        db.execute_unprepared(&sql).await?;
    } else if !actual.is_empty() {
        return Err(conflict());
    }
    indexes::ensure(db, std::slice::from_ref(index)).await?;
    if !indexes::matches_columns(db, &indexes::key_columns(db, index).await?, index.columns) {
        return Err(conflict());
    }
    Ok(())
}

/// MySQL 与 TiDB 没有 `CREATE INDEX IF NOT EXISTS`，索引随建表语句内联；其余方言单独建。
pub(crate) fn create_statements(dialect: SqlDialect, tables: &NotifyTables) -> Vec<String> {
    let (id, options) = crate::seaorm::sql::snowflake_pk(dialect);
    let recipient = recipient_columns(dialect);
    let c = |text| column_comment(dialect, text);
    let row = format!(
        "notification_id VARCHAR(32) NOT NULL{}, channel VARCHAR(32) NOT NULL{}, {recipient}, \
         name VARCHAR(128) NOT NULL{}, body TEXT NOT NULL{}",
        c("关联的通知 ID"),
        c("投递通道名称"),
        c("通知模板名称"),
        c("通知正文")
    );
    let mysql = dialect.is_mysql_family();
    let indexes = tables.indexes(dialect);
    let inline = |table: &str| -> String {
        indexes
            .iter()
            .filter(|index| mysql && index.table == table)
            .map(Index::inline)
            .collect()
    };
    let notifications_table = &tables.notifications;
    let outbox_table = &tables.outbox;
    let dead_letter_table = &tables.dead_letter;

    let mut statements = vec![
        format!(
            "CREATE TABLE IF NOT EXISTS {notifications_table} (id VARCHAR(32) NOT NULL PRIMARY KEY{}, \
             {recipient}, name VARCHAR(128) NOT NULL{}, body TEXT NOT NULL{}, read_at BIGINT NULL{}, \
             created_at BIGINT NOT NULL{}{}){options}{}",
            c("通知 ID（雪花编号字符串）"),
            c("通知模板名称"),
            c("通知正文"),
            c("已读时刻，Unix 毫秒 UTC，NULL 表示未读"),
            c("创建时刻，Unix 毫秒 UTC"),
            inline(notifications_table),
            table_comment(dialect, NOTIFICATIONS_TABLE_COMMENT)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {outbox_table} ({id}{}, {row}, created_at BIGINT NOT NULL{}, \
             lease_owner VARCHAR(96) NULL{}, lease_until BIGINT NOT NULL DEFAULT 0{}, \
             attempts INT NOT NULL DEFAULT 0{}, last_error VARCHAR(512) NULL{}{}){options}{}",
            c("待投递记录 ID（雪花编号）"),
            c("创建时刻，Unix 毫秒 UTC"),
            c("当前领取投递的实例标识"),
            c("领取租约到期时刻，Unix 毫秒 UTC"),
            c("已尝试投递次数"),
            c("最近一次投递错误"),
            inline(outbox_table),
            table_comment(dialect, OUTBOX_TABLE_COMMENT)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {dead_letter_table} ({id}{}, outbox_id BIGINT NOT NULL{}, {row}, \
             reason VARCHAR(512) NOT NULL{}, attempts INT NOT NULL{}, failed_at BIGINT NOT NULL{}{}){options}{}",
            c("死信记录 ID（雪花编号）"),
            c("原 outbox 记录 ID"),
            c("进入死信的原因"),
            c("最终投递尝试次数"),
            c("最终失败时刻，Unix 毫秒 UTC"),
            inline(dead_letter_table),
            table_comment(dialect, DEAD_LETTER_TABLE_COMMENT)
        ),
    ];
    if !mysql {
        statements.extend(indexes.iter().map(Index::separate));
    }
    statements
}

/// 结构探测只读目录：缺表或缺列时语句失败，不改动任何数据。
pub(crate) fn probes(tables: &NotifyTables) -> [String; 3] {
    [
        format!(
            "SELECT id, recipient_kind, recipient_id, name, body, read_at, created_at \
             FROM {} WHERE 1 = 0",
            tables.notifications
        ),
        format!(
            "SELECT id, notification_id, channel, recipient_kind, recipient_id, name, body, \
             created_at, lease_owner, lease_until, attempts, last_error FROM {} WHERE 1 = 0",
            tables.outbox
        ),
        format!(
            "SELECT id, outbox_id, notification_id, channel, recipient_kind, recipient_id, name, \
             body, reason, attempts, failed_at FROM {} WHERE 1 = 0",
            tables.dead_letter
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::create_statements;
    use crate::notify::{MAX_RECIPIENT_ID_BYTES, NotifyTables};
    use crate::seaorm::SqlDialect;

    /// 新建的表给出完整收件人 id 列宽。
    #[test]
    fn the_recipient_id_column_holds_the_longest_recipient() {
        let width = format!("recipient_id VARCHAR({MAX_RECIPIENT_ID_BYTES}) NOT NULL");
        let tables = NotifyTables::default();
        for dialect in [SqlDialect::MySql, SqlDialect::Postgres, SqlDialect::Sqlite] {
            let created = create_statements(dialect, &tables);
            assert!(
                created[..3].iter().all(|table| table.contains(&width)),
                "{dialect:?}"
            );
        }
    }

    /// MySQL 族把索引内联进建表语句，其余方言各用一条可重复执行的 `CREATE INDEX IF NOT EXISTS`。
    #[test]
    fn indexes_are_inline_only_on_the_mysql_family() {
        let tables = NotifyTables::default();
        for dialect in [SqlDialect::MySql, SqlDialect::TiDb] {
            let statements = create_statements(dialect, &tables);
            assert_eq!(statements.len(), 3, "{dialect:?}");
            assert!(statements[0].contains("INDEX kxed_notifications_inbox"));
            assert!(
                statements[1]
                    .contains("id BIGINT NOT NULL PRIMARY KEY COMMENT '待投递记录 ID（雪花编号）'")
            );
            assert!(!statements[1].contains("AUTO_INCREMENT"));
            assert!(
                statements[2]
                    .contains("id BIGINT NOT NULL PRIMARY KEY COMMENT '死信记录 ID（雪花编号）'")
            );
            assert!(statements[2].contains("INDEX kxed_notify_dead_letter_failed"));
        }
        for dialect in [SqlDialect::Postgres, SqlDialect::Sqlite] {
            let statements = create_statements(dialect, &tables);
            assert_eq!(statements.len(), 11, "{dialect:?}");
            assert!(!statements[0].contains("INDEX"));
            assert!(
                statements[3..]
                    .iter()
                    .all(|statement| statement.starts_with("CREATE INDEX IF NOT EXISTS"))
            );
        }
    }

    /// 自定义前缀会同时派生表名与索引名，不含任何 `kxed_` 硬编码残留。
    #[test]
    fn custom_prefix_derives_table_and_index_names() {
        let tables = NotifyTables::with_prefix("acme_").unwrap();
        for dialect in [SqlDialect::MySql, SqlDialect::Postgres, SqlDialect::Sqlite] {
            let statements = create_statements(dialect, &tables);
            assert!(statements[0].contains("acme_notifications"));
            assert!(statements[1].contains("acme_notify_outbox"));
            assert!(statements[2].contains("acme_notify_dead_letter"));
            assert!(
                statements.iter().all(|stmt| !stmt.contains("kxed_")),
                "unexpected kxed_ in {dialect:?}: {statements:?}"
            );
        }
    }
}
