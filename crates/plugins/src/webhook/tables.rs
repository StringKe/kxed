//! Webhook Outbox 表名配置与严格标识符校验（默认 `kxed_webhook_outbox`）。

#[cfg(feature = "webhook-sql")]
use crate::sql_identifier::derived_index_name;
use crate::sql_identifier::is_valid_sql_identifier;
use std::fmt;

/// Webhook Outbox 默认持久化表名。
pub const WEBHOOK_OUTBOX_TABLE: &str = "kxed_webhook_outbox";

/// [`WebhookTables`] 校验错误。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WebhookTablesError {
    EmptyPrefix,
    InvalidIdentifier { field: &'static str, value: String },
}

impl fmt::Display for WebhookTablesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyPrefix => write!(f, "webhook table prefix must not be empty"),
            Self::InvalidIdentifier { field, value } => write!(
                f,
                "invalid SQL table identifier for `{field}`: {value:?} (must match ^[a-zA-Z_][a-zA-Z0-9_]{{0,62}}$)"
            ),
        }
    }
}

impl std::error::Error for WebhookTablesError {}

/// Webhook Outbox SQL 表名配置；默认使用 `kxed_webhook_outbox`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebhookTables {
    pub outbox: String,
}

impl Default for WebhookTables {
    fn default() -> Self {
        Self {
            outbox: WEBHOOK_OUTBOX_TABLE.to_owned(),
        }
    }
}

impl WebhookTables {
    /// 显式指定 Outbox 表名；严格校验符合 `^[a-zA-Z_][a-zA-Z0-9_]{0,62}$`。
    pub fn new(outbox: impl Into<String>) -> Result<Self, WebhookTablesError> {
        let tables = Self {
            outbox: outbox.into(),
        };
        tables.validate()?;
        Ok(tables)
    }

    /// 按统一前缀生成表名（如 `"app"` 或 `"app_"` -> `app_webhook_outbox`）。
    pub fn with_prefix(prefix: &str) -> Result<Self, WebhookTablesError> {
        if prefix.is_empty() {
            return Err(WebhookTablesError::EmptyPrefix);
        }
        let sep = if prefix.ends_with('_') { "" } else { "_" };
        Self::new(format!("{prefix}{sep}webhook_outbox"))
    }

    /// 校验表名合法性。
    pub fn validate(&self) -> Result<(), WebhookTablesError> {
        if !is_valid_sql_identifier(&self.outbox) {
            return Err(WebhookTablesError::InvalidIdentifier {
                field: "outbox",
                value: self.outbox.clone(),
            });
        }
        Ok(())
    }

    #[cfg(feature = "webhook-sql")]
    pub(crate) fn due_index(&self) -> String {
        derived_index_name(&self.outbox, "due")
    }

    #[cfg(feature = "webhook-sql")]
    pub(crate) fn owner_index(&self) -> String {
        derived_index_name(&self.outbox, "owner")
    }
}
