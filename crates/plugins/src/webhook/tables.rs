//! Webhook Outbox 与入站去重表名配置及严格标识符校验（默认 `kxed_webhook_outbox` / `kxed_webhook_inbound_dedupe`）。

#[cfg(feature = "webhook-sql")]
use crate::sql_identifier::derived_index_name;
use kxed_core::database::{validate_distinct_table_names, validate_table_name};
use std::fmt;

/// Webhook Outbox 默认持久化表名。
pub const WEBHOOK_OUTBOX_TABLE: &str = "kxed_webhook_outbox";
/// Webhook 入站去重默认持久化表名。
pub const WEBHOOK_INBOUND_DEDUPE_TABLE: &str = "kxed_webhook_inbound_dedupe";

/// [`WebhookTables`] 校验错误。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WebhookTablesError {
    EmptyPrefix,
    InvalidIdentifier { field: &'static str, value: String },
    DuplicateTable { name: String },
}

impl fmt::Display for WebhookTablesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyPrefix => write!(f, "webhook table prefix must not be empty"),
            Self::InvalidIdentifier { field, value } => write!(
                f,
                "invalid SQL table identifier for `{field}`: {value:?} (must match ^[a-zA-Z_][a-zA-Z0-9_]{{0,62}}$)"
            ),
            Self::DuplicateTable { name } => write!(
                f,
                "duplicate webhook SQL table name `{name}` (outbox and inbound_dedupe must be distinct)"
            ),
        }
    }
}

impl std::error::Error for WebhookTablesError {}

/// Webhook Outbox 与入站去重 SQL 表名配置；默认使用 `kxed_webhook_outbox` 与 `kxed_webhook_inbound_dedupe`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebhookTables {
    pub outbox: String,
    pub inbound_dedupe: String,
}

impl Default for WebhookTables {
    fn default() -> Self {
        Self {
            outbox: WEBHOOK_OUTBOX_TABLE.to_owned(),
            inbound_dedupe: WEBHOOK_INBOUND_DEDUPE_TABLE.to_owned(),
        }
    }
}

impl WebhookTables {
    /// 显式指定 Outbox 表名（入站去重表沿用默认名）；严格校验符合 `^[a-zA-Z_][a-zA-Z0-9_]{0,62}$`。
    pub fn new(outbox: impl Into<String>) -> Result<Self, WebhookTablesError> {
        let tables = Self {
            outbox: outbox.into(),
            inbound_dedupe: WEBHOOK_INBOUND_DEDUPE_TABLE.to_owned(),
        };
        tables.validate()?;
        Ok(tables)
    }

    /// 显式覆写入站去重表名并校验合法性与互异性。
    pub fn with_inbound_dedupe(
        mut self,
        inbound_dedupe: impl Into<String>,
    ) -> Result<Self, WebhookTablesError> {
        self.inbound_dedupe = inbound_dedupe.into();
        self.validate()?;
        Ok(self)
    }

    /// 按统一前缀生成 Outbox 与入站去重表名（如 `"app"` 或 `"app_"` -> `app_webhook_outbox` 与 `app_webhook_inbound_dedupe`）。
    pub fn with_prefix(prefix: &str) -> Result<Self, WebhookTablesError> {
        if prefix.is_empty() {
            return Err(WebhookTablesError::EmptyPrefix);
        }
        let sep = if prefix.ends_with('_') { "" } else { "_" };
        let tables = Self {
            outbox: format!("{prefix}{sep}webhook_outbox"),
            inbound_dedupe: format!("{prefix}{sep}webhook_inbound_dedupe"),
        };
        tables.validate()?;
        Ok(tables)
    }

    /// 校验两张表名合法且互不重复。
    pub fn validate(&self) -> Result<(), WebhookTablesError> {
        if validate_table_name(&self.outbox).is_err() {
            return Err(WebhookTablesError::InvalidIdentifier {
                field: "outbox",
                value: self.outbox.clone(),
            });
        }
        if validate_table_name(&self.inbound_dedupe).is_err() {
            return Err(WebhookTablesError::InvalidIdentifier {
                field: "inbound_dedupe",
                value: self.inbound_dedupe.clone(),
            });
        }
        validate_distinct_table_names(&[&self.outbox, &self.inbound_dedupe]).map_err(|_| {
            WebhookTablesError::DuplicateTable {
                name: self.inbound_dedupe.clone(),
            }
        })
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
