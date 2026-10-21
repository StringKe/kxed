use super::{NotifyStore, DEAD_LETTER_TABLE, NOTIFICATIONS_TABLE, OUTBOX_TABLE};
use crate::{MAX_RECIPIENT_ID_BYTES, MAX_RECIPIENT_KIND_BYTES};
use kxed_plugin_seaorm::sea_orm::{ConnectionTrait, DbErr};
use kxed_plugin_seaorm::sea_orm_migration::async_trait::async_trait;
use kxed_plugin_seaorm::sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};
use kxed_plugin_seaorm::SqlDialect;

/// 收件人与 id 按字节比较：分页游标是 id 的字节序，收件人 id 区分大小写。
const MYSQL_OPTIONS: &str = " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin";

/// 应用按 `created_at` 删旧站内信；积压统计按通道计数并取最早一条；死信按通道分页、按移入时刻到期删除。
/// outbox 领取按 id 序取到期行，claim 索引以 id 打头：沿索引跳过未到期项，取满 LIMIT 条到期行即停，不把全部到期行取出再排序；
/// 代价是 id 靠前的未到期行每轮都被扫过一遍，见 README「投递」。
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
    ("kxed_notify_outbox_claim", "id, lease_until"),
    ("kxed_notify_outbox_owner", "lease_owner"),
    ("kxed_notify_outbox_channel", "channel, created_at"),
];
const DEAD_LETTER_INDEXES: [(&str, &str); 2] = [
    ("kxed_notify_dead_letter_channel", "channel, id"),
    ("kxed_notify_dead_letter_failed", "failed_at"),
];

const TABLES: [&str; 3] = [NOTIFICATIONS_TABLE, OUTBOX_TABLE, DEAD_LETTER_TABLE];

fn recipient_columns() -> String {
    format!(
        "recipient_kind VARCHAR({MAX_RECIPIENT_KIND_BYTES}) NOT NULL, \
         recipient_id VARCHAR({MAX_RECIPIENT_ID_BYTES}) NOT NULL"
    )
}

impl NotifyStore {
    /// 站内信、outbox 与死信三张表的迁移，后加宽的收件人 id 列另占一条。应用把它们并进自己的 `Migrator::migrations()` 最前面，
    /// 与业务表在同一把迁移锁下执行：`SeaOrmPlugin::new().migrate::<Migrator>(lock)`。
    /// `down` 不收窄已加宽的列，再删除三张表连同其中的通知，只在这些数据可以丢弃的库上回滚。
    pub fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(NotifyTables), Box::new(RecipientIdWidth)]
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
        for table in TABLES.into_iter().rev() {
            db.execute_unprepared(&format!("DROP TABLE IF EXISTS {table}"))
                .await?;
        }
        Ok(())
    }
}

/// 建表迁移只在表不存在时建表：收件人 id 列按 `VARCHAR(255)` 建出的库由这一条加宽到 `MAX_RECIPIENT_ID_BYTES`，
/// 新库上宽度已经相同。SQLite 不检查 VARCHAR 长度，不需要改。
struct RecipientIdWidth;

impl MigrationName for RecipientIdWidth {
    fn name(&self) -> &str {
        "m20261018_000001_kxed_notify_recipient_id_width"
    }
}

#[async_trait]
impl MigrationTrait for RecipientIdWidth {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let dialect = kxed_plugin_seaorm::dialect(db).await?;
        for statement in widen_statements(dialect) {
            db.execute_unprepared(&statement).await?;
        }
        Ok(())
    }

    /// 收窄会截断已写入的长 id，回滚保留加宽后的列。
    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}

fn widen_statements(dialect: SqlDialect) -> Vec<String> {
    let width = MAX_RECIPIENT_ID_BYTES;
    TABLES
        .iter()
        .filter_map(|table| match dialect {
            SqlDialect::Postgres => Some(format!(
                "ALTER TABLE {table} ALTER COLUMN recipient_id TYPE VARCHAR({width})"
            )),
            SqlDialect::MySql | SqlDialect::TiDb => Some(format!(
                "ALTER TABLE {table} MODIFY recipient_id VARCHAR({width}) NOT NULL"
            )),
            SqlDialect::Sqlite => None,
        })
        .collect()
}

/// MySQL 与 TiDB 没有 `CREATE INDEX IF NOT EXISTS`，索引随建表语句内联；其余方言单独建。
pub(super) fn create_statements(dialect: SqlDialect) -> Vec<String> {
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
    let recipient = recipient_columns();
    let row = format!(
        "notification_id VARCHAR(32) NOT NULL, channel VARCHAR(32) NOT NULL, {recipient}, \
         name VARCHAR(128) NOT NULL, body TEXT NOT NULL"
    );
    let mut statements = vec![
        format!(
            "CREATE TABLE IF NOT EXISTS {NOTIFICATIONS_TABLE} (id VARCHAR(32) NOT NULL PRIMARY KEY, \
             {recipient}, name VARCHAR(128) NOT NULL, body TEXT NOT NULL, read_at BIGINT NULL, \
             created_at BIGINT NOT NULL{}){options}",
            inline(&NOTIFICATION_INDEXES)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {OUTBOX_TABLE} ({id}, {row}, created_at BIGINT NOT NULL, \
             lease_owner VARCHAR(96) NULL, lease_until BIGINT NOT NULL DEFAULT 0, \
             attempts INT NOT NULL DEFAULT 0, last_error VARCHAR(512) NULL{}){options}",
            inline(&OUTBOX_INDEXES)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {DEAD_LETTER_TABLE} ({id}, outbox_id BIGINT NOT NULL, {row}, \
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
    use super::{create_statements, widen_statements};
    use crate::MAX_RECIPIENT_ID_BYTES;
    use kxed_plugin_seaorm::SqlDialect;

    /// 新建的表与加宽迁移给出同一个收件人 id 列宽；SQLite 不检查长度，没有加宽语句。
    #[test]
    fn the_recipient_id_column_holds_the_longest_recipient() {
        let width = format!("recipient_id VARCHAR({MAX_RECIPIENT_ID_BYTES}) NOT NULL");
        for dialect in [SqlDialect::MySql, SqlDialect::Postgres, SqlDialect::Sqlite] {
            let created = create_statements(dialect);
            assert!(
                created[..3].iter().all(|table| table.contains(&width)),
                "{dialect:?}"
            );
        }
        assert_eq!(widen_statements(SqlDialect::Postgres).len(), 3);
        assert!(widen_statements(SqlDialect::TiDb)
            .iter()
            .all(|statement| statement.ends_with(&width)));
        assert!(widen_statements(SqlDialect::Sqlite).is_empty());
    }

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
