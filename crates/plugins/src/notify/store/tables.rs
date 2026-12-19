use crate::notify::NotifyError;
use crate::seaorm::sql::indexes::Index;
use crate::seaorm::SqlDialect;

pub const NOTIFICATIONS_TABLE: &str = "kxed_notifications";
pub const OUTBOX_TABLE: &str = "kxed_notify_outbox";
pub const DEAD_LETTER_TABLE: &str = "kxed_notify_dead_letter";

const NOTIFICATIONS_SUFFIX: &str = "notifications";
const OUTBOX_SUFFIX: &str = "notify_outbox";
const DEAD_LETTER_SUFFIX: &str = "notify_dead_letter";

/// `notify` SQL 后端使用的三张物理表名配置，默认为 `kxed_notifications`、`kxed_notify_outbox`、`kxed_notify_dead_letter`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotifyTables {
    pub notifications: String,
    pub outbox: String,
    pub dead_letter: String,
}

impl Default for NotifyTables {
    fn default() -> Self {
        Self {
            notifications: NOTIFICATIONS_TABLE.to_owned(),
            outbox: OUTBOX_TABLE.to_owned(),
            dead_letter: DEAD_LETTER_TABLE.to_owned(),
        }
    }
}

impl NotifyTables {
    /// 显式指定三张表名并校验标识符格式与互不重复。
    pub fn new(
        notifications: impl Into<String>,
        outbox: impl Into<String>,
        dead_letter: impl Into<String>,
    ) -> Result<Self, NotifyError> {
        let tables = Self {
            notifications: notifications.into(),
            outbox: outbox.into(),
            dead_letter: dead_letter.into(),
        };
        tables.validate()?;
        Ok(tables)
    }

    /// 按统一前缀派生三张表名（如 `"app_"` -> `app_notifications`、`app_notify_outbox`、`app_notify_dead_letter`）。
    pub fn with_prefix(prefix: &str) -> Result<Self, NotifyError> {
        Self::new(
            format!("{prefix}{NOTIFICATIONS_SUFFIX}"),
            format!("{prefix}{OUTBOX_SUFFIX}"),
            format!("{prefix}{DEAD_LETTER_SUFFIX}"),
        )
    }

    /// 严格校验三张表名均满足 `^[a-zA-Z_][a-zA-Z0-9_]{0,62}$` 且互不重复。
    pub fn validate(&self) -> Result<(), NotifyError> {
        validate_ident("notifications", &self.notifications)?;
        validate_ident("outbox", &self.outbox)?;
        validate_ident("dead_letter", &self.dead_letter)?;
        if self.notifications == self.outbox
            || self.notifications == self.dead_letter
            || self.outbox == self.dead_letter
        {
            return Err(NotifyError::invalid(
                "notify table names must be distinct across notifications, outbox and dead_letter",
            ));
        }
        Ok(())
    }

    pub(super) fn indexes(&self, dialect: SqlDialect) -> [Index<'_>; 8] {
        let n = self.notifications.as_str();
        let o = self.outbox.as_str();
        let d = self.dead_letter.as_str();
        let [unread, inbox, created, claim, owner, channel, dead_channel, failed] =
            crate::sql_identifier::index_names(
                dialect,
                &[n, o, d],
                [
                    (n, "unread"),
                    (n, "inbox"),
                    (n, "created"),
                    (o, "claim"),
                    (o, "owner"),
                    (o, "channel"),
                    (d, "channel"),
                    (d, "failed"),
                ],
            );
        use super::comments::{
            CHANNEL_INDEX_COMMENT, CLAIM_INDEX_COMMENT, CREATED_INDEX_COMMENT,
            DEAD_CHANNEL_INDEX_COMMENT, FAILED_INDEX_COMMENT, INBOX_INDEX_COMMENT,
            OWNER_INDEX_COMMENT, UNREAD_INDEX_COMMENT,
        };
        [
            Index::new(n, inbox, "recipient_kind, recipient_id, id")
                .with_comment(INBOX_INDEX_COMMENT),
            Index::new(n, unread, "recipient_kind, recipient_id, read_at, id")
                .with_comment(UNREAD_INDEX_COMMENT),
            Index::new(n, created, "created_at").with_comment(CREATED_INDEX_COMMENT),
            Index::new(o, claim, "id, lease_until").with_comment(CLAIM_INDEX_COMMENT),
            Index::new(o, owner, "lease_owner").with_comment(OWNER_INDEX_COMMENT),
            Index::new(o, channel, "channel, created_at").with_comment(CHANNEL_INDEX_COMMENT),
            Index::new(d, dead_channel, "channel, id").with_comment(DEAD_CHANNEL_INDEX_COMMENT),
            Index::new(d, failed, "failed_at").with_comment(FAILED_INDEX_COMMENT),
        ]
    }

    /// 默认表名返回 `None` 保持既有迁移名不变；非默认前缀或自定义表名派生稳定唯一后缀避免同库冲突。
    pub(crate) fn migration_name_suffix(&self) -> Option<String> {
        if *self == Self::default() {
            return None;
        }
        if let (Some(p1), Some(p2), Some(p3)) = (
            self.notifications.strip_suffix(NOTIFICATIONS_SUFFIX),
            self.outbox.strip_suffix(OUTBOX_SUFFIX),
            self.dead_letter.strip_suffix(DEAD_LETTER_SUFFIX),
        ) {
            if p1 == p2 && p2 == p3 {
                let trimmed = p1.trim_end_matches('_');
                return Some(if trimmed.is_empty() {
                    "bare".to_owned()
                } else {
                    trimmed.to_owned()
                });
            }
        }
        let hash = fnv1a_64(&[
            self.notifications.as_bytes(),
            b"|",
            self.outbox.as_bytes(),
            b"|",
            self.dead_letter.as_bytes(),
        ]);
        Some(format!("{}_{hash:08x}", self.notifications))
    }
}

fn fnv1a_64(parts: &[&[u8]]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for &byte in *part {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    hash
}

fn validate_ident(field: &str, name: &str) -> Result<(), NotifyError> {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > 63 {
        return Err(NotifyError::invalid(format!(
            "notify {field} table name {name:?} must be 1..=63 ASCII bytes"
        )));
    }
    let first = bytes[0];
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return Err(NotifyError::invalid(format!(
            "notify {field} table name {name:?} must start with an ASCII letter or `_`"
        )));
    }
    if !bytes[1..]
        .iter()
        .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
    {
        return Err(NotifyError::invalid(format!(
            "notify {field} table name {name:?} may only contain ASCII letters, digits and `_`"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_matches_kxed_prefix() {
        assert_eq!(
            NotifyTables::default(),
            NotifyTables::with_prefix("kxed_").unwrap()
        );
        assert_eq!(
            NotifyTables::with_prefix("app_").unwrap(),
            NotifyTables {
                notifications: "app_notifications".to_owned(),
                outbox: "app_notify_outbox".to_owned(),
                dead_letter: "app_notify_dead_letter".to_owned(),
            }
        );
        assert_eq!(
            NotifyTables::with_prefix("").unwrap(),
            NotifyTables {
                notifications: "notifications".to_owned(),
                outbox: "notify_outbox".to_owned(),
                dead_letter: "notify_dead_letter".to_owned(),
            }
        );
    }

    #[test]
    fn rejects_invalid_identifiers_and_duplicates() {
        assert!(NotifyTables::with_prefix("1bad_").is_err());
        assert!(NotifyTables::with_prefix("bad-prefix_").is_err());
        assert!(NotifyTables::with_prefix("bad;drop_").is_err());
        assert!(NotifyTables::new("", "b", "c").is_err());
        assert!(NotifyTables::new("a".repeat(64), "b", "c").is_err());
        assert!(NotifyTables::new("a".repeat(63), "b", "c").is_ok());
        assert!(NotifyTables::new("dup", "dup", "other").is_err());
        assert!(NotifyTables::new("dup", "other", "dup").is_err());
        assert!(NotifyTables::new("other", "dup", "dup").is_err());
    }

    #[test]
    fn migrations_for_non_default_tables_derive_unique_names() {
        use crate::notify::NotifyStore;

        let default_m = NotifyStore::migrations();
        let default_names: Vec<&str> = default_m.iter().map(|m| m.name()).collect();
        assert_eq!(
            default_names,
            vec![
                "m20261013_000001_kxed_notify_tables",
                "m20261211_000001_kxed_notify_unread_index",
                "m20261220_000005_kxed_notify_comments",
            ]
        );

        let acme =
            NotifyStore::migrations_for(NotifyTables::with_prefix("acme_").unwrap()).unwrap();
        let acme_names: Vec<&str> = acme.iter().map(|m| m.name()).collect();
        assert_eq!(
            acme_names,
            vec![
                "m20261013_000001_kxed_notify_tables_acme",
                "m20261211_000001_kxed_notify_unread_index_acme",
                "m20261220_000005_kxed_notify_comments_acme",
            ]
        );

        let bare = NotifyStore::migrations_for(NotifyTables::with_prefix("").unwrap()).unwrap();
        assert_eq!(bare[0].name(), "m20261013_000001_kxed_notify_tables_bare");

        let custom_a =
            NotifyStore::migrations_for(NotifyTables::new("n_a", "o_a", "d_a").unwrap()).unwrap();
        let custom_b =
            NotifyStore::migrations_for(NotifyTables::new("n_a", "o_b", "d_b").unwrap()).unwrap();
        assert_ne!(custom_a[0].name(), custom_b[0].name());
        assert_ne!(custom_a[1].name(), custom_b[1].name());
        assert_ne!(custom_a[2].name(), custom_b[2].name());
    }

    #[cfg(feature = "seaorm-sqlite")]
    #[tokio::test]
    async fn unread_index_covers_cursor_pagination_and_upgrades_idempotently() {
        use crate::notify::NotifyStore;
        use crate::seaorm::sea_orm::{ConnectionTrait, Database, DbBackend, Statement};
        use crate::seaorm::sea_orm_migration::SchemaManager;

        let db = Database::connect("sqlite::memory:").await.unwrap();
        let manager = SchemaManager::new(&db);
        let migrations = NotifyStore::migrations();
        assert_eq!(migrations.len(), 3);
        for migration in &migrations {
            migration.up(&manager).await.unwrap();
        }
        // 幂等重跑
        migrations[1].up(&manager).await.unwrap();

        let cols = |db: &crate::seaorm::sea_orm::DatabaseConnection| {
            let db = db.clone();
            async move {
                let stmt = Statement::from_string(
                    DbBackend::Sqlite,
                    "PRAGMA index_info(kxed_notifications_unread)",
                );
                db.query_all_raw(stmt)
                    .await
                    .unwrap()
                    .into_iter()
                    .map(|row| row.try_get::<String>("", "name").unwrap())
                    .collect::<Vec<_>>()
            }
        };
        assert_eq!(
            cols(&db).await,
            vec!["recipient_kind", "recipient_id", "read_at", "id"]
        );

        let sql = "EXPLAIN QUERY PLAN SELECT id, name, body, read_at, created_at \
                   FROM kxed_notifications \
                   WHERE recipient_kind = 'user' AND recipient_id = 'u1' \
                   AND read_at IS NULL AND id < '9999999999999999999' \
                   ORDER BY id DESC LIMIT 20";
        let plan = db
            .query_all_raw(Statement::from_string(DbBackend::Sqlite, sql))
            .await
            .unwrap()
            .into_iter()
            .map(|row| row.try_get::<String>("", "detail").unwrap())
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(
            plan.contains("kxed_notifications_unread") && !plan.contains("TEMP B-TREE"),
            "expected unread cursor query to use unread index without TEMP B-TREE, got: {plan}"
        );

        // 模拟存量库（旧 3 列索引）再幂等升级
        migrations[1].down(&manager).await.unwrap();
        assert_eq!(
            cols(&db).await,
            vec!["recipient_kind", "recipient_id", "read_at"]
        );
        migrations[1].up(&manager).await.unwrap();
        migrations[1].up(&manager).await.unwrap();
        assert_eq!(
            cols(&db).await,
            vec!["recipient_kind", "recipient_id", "read_at", "id"]
        );
    }
}
