use super::{NotifyStore, NotifyTables};
use crate::notify::{NotifyError, MAX_RECIPIENT_ID_BYTES, MAX_RECIPIENT_KIND_BYTES};
use crate::outbox::sql::{create_index_statements, inline_indexes};
use crate::seaorm::sea_orm::{ConnectionTrait, DbErr, Statement};
use crate::seaorm::sea_orm_migration::async_trait::async_trait;
use crate::seaorm::sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};
use crate::seaorm::SqlDialect;

fn recipient_columns() -> String {
    format!(
        "recipient_kind VARCHAR({MAX_RECIPIENT_KIND_BYTES}) NOT NULL, \
         recipient_id VARCHAR({MAX_RECIPIENT_ID_BYTES}) NOT NULL"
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
    vec![
        Box::new(NotifyTablesMigration {
            tables: tables.clone(),
            migration_name: tables_name,
        }),
        Box::new(NotifyUnreadIndexMigration {
            tables,
            migration_name: index_name,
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
        crate::seaorm::sql::execute_statements(db, &create_statements(dialect, &self.tables)).await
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
        let db = manager.get_connection();
        let dialect = crate::seaorm::dialect(db).await?;
        recreate_unread_index(
            db,
            dialect,
            &self.tables,
            "recipient_kind, recipient_id, read_at, id",
            true,
        )
        .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let dialect = crate::seaorm::dialect(db).await?;
        recreate_unread_index(
            db,
            dialect,
            &self.tables,
            "recipient_kind, recipient_id, read_at",
            false,
        )
        .await
    }
}

async fn recreate_unread_index(
    db: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &NotifyTables,
    columns: &str,
    expect_id_column: bool,
) -> Result<(), DbErr> {
    let table = &tables.notifications;
    let index = tables.unread_index_name();
    if dialect.is_mysql_family() {
        let (exists, has_id) = mysql_unread_index_state(db, table, &index).await?;
        if exists && has_id == expect_id_column {
            return Ok(());
        }
        if exists {
            db.execute_unprepared(&format!("DROP INDEX {index} ON {table}"))
                .await?;
        }
        let sql = format!("CREATE INDEX {index} ON {table} ({columns})");
        if let Err(error) = db.execute_unprepared(&sql).await {
            let text = error.to_string().to_ascii_lowercase();
            if text.contains("duplicate key name") || text.contains("1061") {
                return Ok(());
            }
            return Err(error);
        }
        return Ok(());
    }
    db.execute_unprepared(&format!("DROP INDEX IF EXISTS {index}"))
        .await?;
    db.execute_unprepared(&format!(
        "CREATE INDEX IF NOT EXISTS {index} ON {table} ({columns})"
    ))
    .await?;
    Ok(())
}

async fn mysql_unread_index_state(
    db: &impl ConnectionTrait,
    table_name: &str,
    index_name: &str,
) -> Result<(bool, bool), DbErr> {
    let sql = format!(
        "SELECT CAST(COUNT(*) AS SIGNED), \
         CAST(SUM(CASE WHEN column_name = 'id' THEN 1 ELSE 0 END) AS SIGNED) \
         FROM information_schema.statistics \
         WHERE table_schema = DATABASE() AND table_name = '{table_name}' AND index_name = '{index_name}'"
    );
    let stmt = Statement::from_string(db.get_database_backend(), sql);
    let row = db.query_one_raw(stmt).await?;
    let total = row
        .as_ref()
        .and_then(|r| r.try_get_by_index::<i64>(0).ok())
        .unwrap_or(0);
    let id_cols = row
        .as_ref()
        .and_then(|r| r.try_get_by_index::<Option<i64>>(1).ok().flatten())
        .unwrap_or(0);
    Ok((total > 0, id_cols > 0))
}

/// MySQL 与 TiDB 没有 `CREATE INDEX IF NOT EXISTS`，索引随建表语句内联；其余方言单独建。
pub(crate) fn create_statements(dialect: SqlDialect, tables: &NotifyTables) -> Vec<String> {
    let (id, options) = crate::seaorm::sql::snowflake_pk(dialect);
    let recipient = recipient_columns();
    let row = format!(
        "notification_id VARCHAR(32) NOT NULL, channel VARCHAR(32) NOT NULL, {recipient}, \
         name VARCHAR(128) NOT NULL, body TEXT NOT NULL"
    );
    let notification_indexes = tables.notifications_indexes();
    let outbox_indexes = tables.outbox_indexes();
    let dead_letter_indexes = tables.dead_letter_indexes();
    let notif_idx_refs: Vec<(&str, &str)> = notification_indexes
        .iter()
        .map(|(name, cols)| (name.as_str(), *cols))
        .collect();
    let outbox_idx_refs: Vec<(&str, &str)> = outbox_indexes
        .iter()
        .map(|(name, cols)| (name.as_str(), *cols))
        .collect();
    let dead_idx_refs: Vec<(&str, &str)> = dead_letter_indexes
        .iter()
        .map(|(name, cols)| (name.as_str(), *cols))
        .collect();

    let notifications_table = &tables.notifications;
    let outbox_table = &tables.outbox;
    let dead_letter_table = &tables.dead_letter;

    let mut statements = vec![
        format!(
            "CREATE TABLE IF NOT EXISTS {notifications_table} (id VARCHAR(32) NOT NULL PRIMARY KEY, \
             {recipient}, name VARCHAR(128) NOT NULL, body TEXT NOT NULL, read_at BIGINT NULL, \
             created_at BIGINT NOT NULL{}){options}",
            inline_indexes(dialect, &notif_idx_refs)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {outbox_table} ({id}, {row}, created_at BIGINT NOT NULL, \
             lease_owner VARCHAR(96) NULL, lease_until BIGINT NOT NULL DEFAULT 0, \
             attempts INT NOT NULL DEFAULT 0, last_error VARCHAR(512) NULL{}){options}",
            inline_indexes(dialect, &outbox_idx_refs)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {dead_letter_table} ({id}, outbox_id BIGINT NOT NULL, {row}, \
             reason VARCHAR(512) NOT NULL, attempts INT NOT NULL, failed_at BIGINT NOT NULL{}){options}",
            inline_indexes(dialect, &dead_idx_refs)
        ),
    ];
    statements.extend(create_index_statements(
        dialect,
        notifications_table,
        &notif_idx_refs,
    ));
    statements.extend(create_index_statements(
        dialect,
        outbox_table,
        &outbox_idx_refs,
    ));
    statements.extend(create_index_statements(
        dialect,
        dead_letter_table,
        &dead_idx_refs,
    ));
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
    use crate::notify::{NotifyTables, MAX_RECIPIENT_ID_BYTES};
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
            assert!(statements[1].contains("id BIGINT NOT NULL PRIMARY KEY"));
            assert!(!statements[1].contains("AUTO_INCREMENT"));
            assert!(statements[2].contains("INDEX kxed_notify_dead_letter_failed"));
        }
        for dialect in [SqlDialect::Postgres, SqlDialect::Sqlite] {
            let statements = create_statements(dialect, &tables);
            assert_eq!(statements.len(), 11, "{dialect:?}");
            assert!(!statements[0].contains("INDEX"));
            assert!(statements[3..]
                .iter()
                .all(|statement| statement.starts_with("CREATE INDEX IF NOT EXISTS")));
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
