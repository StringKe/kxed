use super::{NotifyStore, DEAD_LETTER_TABLE, NOTIFICATIONS_TABLE, OUTBOX_TABLE};
use kxed_plugin_seaorm::sea_orm::{ConnectionTrait, DbErr};
use kxed_plugin_seaorm::sea_orm_migration::async_trait::async_trait;
use kxed_plugin_seaorm::sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};
use kxed_plugin_seaorm::SqlDialect;

/// 收件人与 id 按字节比较：分页游标是 id 的字节序，收件人 id 区分大小写。
const MYSQL_OPTIONS: &str = " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin";

/// 应用按 `created_at` 删旧站内信；积压统计按通道聚合 outbox；死信按通道分页、按移入时刻到期删除。
const NOTIFICATION_INDEXES: [(&str, &str); 3] = [
    (
        "kxed_notifications_inbox",
        "recipient_kind, recipient_id, id",
    ),
    (
        "kxed_notifications_unread",
        "recipient_kind, recipient_id, read_at",
    ),
    ("kxed_notifications_created", "created_at"),
];
const OUTBOX_INDEXES: [(&str, &str); 3] = [
    ("kxed_notify_outbox_claim", "lease_until, id"),
    ("kxed_notify_outbox_owner", "lease_owner"),
    ("kxed_notify_outbox_channel", "channel, created_at"),
];
const DEAD_LETTER_INDEXES: [(&str, &str); 2] = [
    ("kxed_notify_dead_letter_channel", "channel, id"),
    ("kxed_notify_dead_letter_failed", "failed_at"),
];

const ROW: &str = "notification_id VARCHAR(32) NOT NULL, channel VARCHAR(32) NOT NULL, \
     recipient_kind VARCHAR(64) NOT NULL, recipient_id VARCHAR(255) NOT NULL, \
     name VARCHAR(128) NOT NULL, body TEXT NOT NULL";

impl NotifyStore {
    /// 站内信、outbox 与死信三张表的迁移。应用把它并进自己的 `Migrator::migrations()` 最前面，
    /// 与业务表在同一把迁移锁下执行：`SeaOrmPlugin::new().migrate::<Migrator>(lock)`。
    /// `down` 删除三张表连同其中的通知，只在这些数据可以丢弃的库上回滚。
    pub fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(NotifyTables)]
    }
}

struct NotifyTables;

impl MigrationName for NotifyTables {
    fn name(&self) -> &str {
        "m20261013_000001_kxed_notify_tables"
    }
}

#[async_trait]
impl MigrationTrait for NotifyTables {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let dialect = kxed_plugin_seaorm::dialect(db).await?;
        for statement in create_statements(dialect) {
            db.execute_unprepared(&statement).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for table in [DEAD_LETTER_TABLE, OUTBOX_TABLE, NOTIFICATIONS_TABLE] {
            db.execute_unprepared(&format!("DROP TABLE IF EXISTS {table}"))
                .await?;
        }
        Ok(())
    }
}

/// MySQL 与 TiDB 没有 `CREATE INDEX IF NOT EXISTS`，索引随建表语句内联；其余方言单独建。
fn create_statements(dialect: SqlDialect) -> Vec<String> {
    let mysql = dialect.is_mysql_family();
    let (id, options) = match dialect {
        SqlDialect::Postgres => ("id BIGSERIAL PRIMARY KEY", ""),
        SqlDialect::Sqlite => ("id INTEGER PRIMARY KEY AUTOINCREMENT", ""),
        SqlDialect::MySql | SqlDialect::TiDb => (
            "id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY",
            MYSQL_OPTIONS,
        ),
    };
    let inline = |indexes: &[(&str, &str)]| -> String {
        if !mysql {
            return String::new();
        }
        indexes
            .iter()
            .map(|(name, columns)| format!(", INDEX {name} ({columns})"))
            .collect()
    };
    let mut statements = vec![
        format!(
            "CREATE TABLE IF NOT EXISTS {NOTIFICATIONS_TABLE} (id VARCHAR(32) NOT NULL PRIMARY KEY, \
             recipient_kind VARCHAR(64) NOT NULL, recipient_id VARCHAR(255) NOT NULL, \
             name VARCHAR(128) NOT NULL, body TEXT NOT NULL, read_at BIGINT NULL, \
             created_at BIGINT NOT NULL{}){options}",
            inline(&NOTIFICATION_INDEXES)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {OUTBOX_TABLE} ({id}, {ROW}, created_at BIGINT NOT NULL, \
             lease_owner VARCHAR(96) NULL, lease_until BIGINT NOT NULL DEFAULT 0, \
             attempts INT NOT NULL DEFAULT 0, last_error VARCHAR(512) NULL{}){options}",
            inline(&OUTBOX_INDEXES)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {DEAD_LETTER_TABLE} ({id}, outbox_id BIGINT NOT NULL, {ROW}, \
             reason VARCHAR(512) NOT NULL, attempts INT NOT NULL, failed_at BIGINT NOT NULL{}){options}",
            inline(&DEAD_LETTER_INDEXES)
        ),
    ];
    if !mysql {
        let separate = NOTIFICATION_INDEXES
            .iter()
            .map(|index| (NOTIFICATIONS_TABLE, index))
            .chain(OUTBOX_INDEXES.iter().map(|index| (OUTBOX_TABLE, index)))
            .chain(
                DEAD_LETTER_INDEXES
                    .iter()
                    .map(|index| (DEAD_LETTER_TABLE, index)),
            );
        for (table, (name, columns)) in separate {
            statements.push(format!(
                "CREATE INDEX IF NOT EXISTS {name} ON {table} ({columns})"
            ));
        }
    }
    statements
}

/// 结构探测只读目录：缺表或缺列时语句失败，不改动任何数据。
pub(crate) fn probes() -> [String; 3] {
    [
        format!(
            "SELECT id, recipient_kind, recipient_id, name, body, read_at, created_at \
             FROM {NOTIFICATIONS_TABLE} WHERE 1 = 0"
        ),
        format!(
            "SELECT id, notification_id, channel, recipient_kind, recipient_id, name, body, \
             created_at, lease_owner, lease_until, attempts, last_error FROM {OUTBOX_TABLE} WHERE 1 = 0"
        ),
        format!(
            "SELECT id, outbox_id, notification_id, channel, recipient_kind, recipient_id, name, \
             body, reason, attempts, failed_at FROM {DEAD_LETTER_TABLE} WHERE 1 = 0"
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::create_statements;
    use kxed_plugin_seaorm::SqlDialect;

    /// MySQL 族把索引内联进建表语句，其余方言各用一条可重复执行的 `CREATE INDEX IF NOT EXISTS`。
    #[test]
    fn indexes_are_inline_only_on_the_mysql_family() {
        for dialect in [SqlDialect::MySql, SqlDialect::TiDb] {
            let statements = create_statements(dialect);
            assert_eq!(statements.len(), 3, "{dialect:?}");
            assert!(statements[0].contains("INDEX kxed_notifications_inbox"));
            assert!(statements[1].contains("AUTO_INCREMENT"));
            assert!(statements[2].contains("INDEX kxed_notify_dead_letter_failed"));
        }
        for dialect in [SqlDialect::Postgres, SqlDialect::Sqlite] {
            let statements = create_statements(dialect);
            assert_eq!(statements.len(), 11, "{dialect:?}");
            assert!(!statements[0].contains("INDEX"));
            assert!(statements[3..]
                .iter()
                .all(|statement| statement.starts_with("CREATE INDEX IF NOT EXISTS")));
        }
    }
}
