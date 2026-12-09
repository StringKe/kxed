use crate::notify::NotifyError;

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

    pub(crate) fn notifications_indexes(&self) -> [(String, &'static str); 3] {
        [
            (
                format!("{}_inbox", self.notifications),
                "recipient_kind, recipient_id, id",
            ),
            (
                format!("{}_unread", self.notifications),
                "recipient_kind, recipient_id, read_at",
            ),
            (format!("{}_created", self.notifications), "created_at"),
        ]
    }

    pub(crate) fn outbox_indexes(&self) -> [(String, &'static str); 3] {
        [
            (format!("{}_claim", self.outbox), "id, lease_until"),
            (format!("{}_owner", self.outbox), "lease_owner"),
            (format!("{}_channel", self.outbox), "channel, created_at"),
        ]
    }

    pub(crate) fn dead_letter_indexes(&self) -> [(String, &'static str); 2] {
        [
            (format!("{}_channel", self.dead_letter), "channel, id"),
            (format!("{}_failed", self.dead_letter), "failed_at"),
        ]
    }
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
}
