//! SQL 可靠推送表名配置与严格标识符校验（默认 `kxed_reliable_push_topics` / `kxed_reliable_push_events`）。

#[cfg(feature = "reliable-push-sql")]
use crate::sql_identifier::derived_index_name;
use crate::sql_identifier::is_valid_sql_identifier;
use std::fmt;

/// 默认主题水位表名。
pub const DEFAULT_TOPICS_TABLE: &str = "kxed_reliable_push_topics";
/// 默认事件日志表名。
pub const DEFAULT_EVENTS_TABLE: &str = "kxed_reliable_push_events";

/// [`ReliablePushTables`] 校验错误。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReliablePushTablesError {
    EmptyPrefix,
    InvalidIdentifier { field: &'static str, value: String },
    DuplicateTableName { name: String },
}

impl fmt::Display for ReliablePushTablesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyPrefix => write!(f, "reliable_push table prefix must not be empty"),
            Self::InvalidIdentifier { field, value } => write!(
                f,
                "invalid SQL table identifier for `{field}`: {value:?} (must match ^[a-zA-Z_][a-zA-Z0-9_]{{0,62}}$)"
            ),
            Self::DuplicateTableName { name } => write!(
                f,
                "duplicate reliable_push table name: {name:?} (topics and events must be distinct)"
            ),
        }
    }
}

impl std::error::Error for ReliablePushTablesError {}

/// SQL 可靠推送表名配置；默认使用 `kxed_reliable_push_topics` 与 `kxed_reliable_push_events`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReliablePushTables {
    pub topics: String,
    pub events: String,
}

impl Default for ReliablePushTables {
    fn default() -> Self {
        Self {
            topics: DEFAULT_TOPICS_TABLE.to_owned(),
            events: DEFAULT_EVENTS_TABLE.to_owned(),
        }
    }
}

impl ReliablePushTables {
    /// 显式指定两张表名；严格校验每张表名符合 `^[a-zA-Z_][a-zA-Z0-9_]{0,62}$` 且互不重复。
    pub fn new(
        topics: impl Into<String>,
        events: impl Into<String>,
    ) -> Result<Self, ReliablePushTablesError> {
        let tables = Self {
            topics: topics.into(),
            events: events.into(),
        };
        tables.validate()?;
        Ok(tables)
    }

    /// 按统一前缀生成两张表名（如 `"app"` 或 `"app_"` -> `app_reliable_push_topics` / `app_reliable_push_events`）。
    pub fn with_prefix(prefix: &str) -> Result<Self, ReliablePushTablesError> {
        if prefix.is_empty() {
            return Err(ReliablePushTablesError::EmptyPrefix);
        }
        let sep = if prefix.ends_with('_') { "" } else { "_" };
        Self::new(
            format!("{prefix}{sep}reliable_push_topics"),
            format!("{prefix}{sep}reliable_push_events"),
        )
    }

    /// 校验表名合法性与唯一性。
    pub fn validate(&self) -> Result<(), ReliablePushTablesError> {
        for (field, value) in [("topics", &self.topics), ("events", &self.events)] {
            if !is_valid_sql_identifier(value) {
                return Err(ReliablePushTablesError::InvalidIdentifier {
                    field,
                    value: value.clone(),
                });
            }
        }
        if self.topics == self.events {
            return Err(ReliablePushTablesError::DuplicateTableName {
                name: self.topics.clone(),
            });
        }
        Ok(())
    }

    #[cfg(feature = "reliable-push-sql")]
    pub(crate) fn events_expiry_index(&self) -> String {
        derived_index_name(&self.events, "expiry")
    }
}
