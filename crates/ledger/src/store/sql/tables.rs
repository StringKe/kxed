//! SQL 账本存储表名配置与标识符校验。

use std::collections::HashSet;

pub const DEFAULT_GROUPS_TABLE: &str = "kxed_ledger_groups";
pub const DEFAULT_ACCOUNTS_TABLE: &str = "kxed_ledger_accounts";
pub const DEFAULT_EVENTS_TABLE: &str = "kxed_ledger_events";
pub const DEFAULT_TRANSFERS_TABLE: &str = "kxed_ledger_transfers";
pub const DEFAULT_TOMBSTONES_TABLE: &str = "kxed_ledger_tombstones";
pub const MAX_SQL_IDENTIFIER_LEN: usize = 63;

const DEFAULT_EVENTS_GROUP_SEQ_INDEX: &str = "kxed_ledger_events_group_seq";

/// [`LedgerTables`] 校验错误。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LedgerTablesError {
    #[error("ledger table prefix must not be empty")]
    EmptyPrefix,
    #[error("invalid SQL table identifier for `{field}`: {value:?} (must match ^[a-zA-Z_][a-zA-Z0-9_]{{0,62}}$)")]
    InvalidIdentifier { field: &'static str, value: String },
    #[error("duplicate ledger table name: {name:?} (all 5 tables must be distinct)")]
    DuplicateTableName { name: String },
}

fn is_valid_sql_identifier(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_SQL_IDENTIFIER_LEN {
        return false;
    }
    let first = bytes[0];
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
}

/// `SqlLedgerStore` 使用的 5 张核心表名配置；默认使用 `kxed_ledger_*`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LedgerTables {
    pub groups: String,
    pub accounts: String,
    pub events: String,
    pub transfers: String,
    pub tombstones: String,
}

impl Default for LedgerTables {
    fn default() -> Self {
        Self {
            groups: DEFAULT_GROUPS_TABLE.to_owned(),
            accounts: DEFAULT_ACCOUNTS_TABLE.to_owned(),
            events: DEFAULT_EVENTS_TABLE.to_owned(),
            transfers: DEFAULT_TRANSFERS_TABLE.to_owned(),
            tombstones: DEFAULT_TOMBSTONES_TABLE.to_owned(),
        }
    }
}

impl LedgerTables {
    /// 显式指定 5 张表名；严格校验每张表名符合 `^[a-zA-Z_][a-zA-Z0-9_]{0,62}$` 且互不重复。
    pub fn new(
        groups: impl Into<String>,
        accounts: impl Into<String>,
        events: impl Into<String>,
        transfers: impl Into<String>,
        tombstones: impl Into<String>,
    ) -> Result<Self, LedgerTablesError> {
        let tables = Self {
            groups: groups.into(),
            accounts: accounts.into(),
            events: events.into(),
            transfers: transfers.into(),
            tombstones: tombstones.into(),
        };
        tables.validate()?;
        Ok(tables)
    }

    /// 按统一前缀生成 5 张表名（如 `"app"` 或 `"app_"` -> `app_ledger_groups` / `app_ledger_accounts` / `app_ledger_events` / `app_ledger_transfers` / `app_ledger_tombstones`）。
    pub fn with_prefix(prefix: &str) -> Result<Self, LedgerTablesError> {
        if prefix.is_empty() {
            return Err(LedgerTablesError::EmptyPrefix);
        }
        let sep = if prefix.ends_with('_') { "" } else { "_" };
        Self::new(
            format!("{prefix}{sep}ledger_groups"),
            format!("{prefix}{sep}ledger_accounts"),
            format!("{prefix}{sep}ledger_events"),
            format!("{prefix}{sep}ledger_transfers"),
            format!("{prefix}{sep}ledger_tombstones"),
        )
    }

    /// 校验当前配置中的 5 张表名均合法且互不重复。
    pub fn validate(&self) -> Result<(), LedgerTablesError> {
        let entries = [
            ("groups", &self.groups),
            ("accounts", &self.accounts),
            ("events", &self.events),
            ("transfers", &self.transfers),
            ("tombstones", &self.tombstones),
        ];
        let mut seen = HashSet::with_capacity(entries.len());
        for (field, value) in entries {
            if !is_valid_sql_identifier(value) {
                return Err(LedgerTablesError::InvalidIdentifier {
                    field,
                    value: value.clone(),
                });
            }
            if !seen.insert(value.as_str()) {
                return Err(LedgerTablesError::DuplicateTableName {
                    name: value.clone(),
                });
            }
        }
        Ok(())
    }

    pub(super) fn events_group_seq_index(&self) -> String {
        if self.events == DEFAULT_EVENTS_TABLE {
            DEFAULT_EVENTS_GROUP_SEQ_INDEX.to_owned()
        } else {
            bounded_index_name(&self.events, "group_seq")
        }
    }
}

fn bounded_index_name(table: &str, suffix: &str) -> String {
    let full = format!("idx_{table}_{suffix}");
    if full.len() <= MAX_SQL_IDENTIFIER_LEN {
        return full;
    }
    let hash = blake3::hash(full.as_bytes()).to_hex();
    let tag = &hash.as_str()[..8];
    let overhead = "idx_".len() + 1 + tag.len() + 1 + suffix.len();
    let keep = MAX_SQL_IDENTIFIER_LEN.saturating_sub(overhead);
    format!("idx_{}_{}_{}", &table[..keep.min(table.len())], tag, suffix)
}

#[cfg(test)]
mod tests {
    use super::{is_valid_sql_identifier, LedgerTables, LedgerTablesError, MAX_SQL_IDENTIFIER_LEN};

    #[test]
    fn default_uses_kxed_prefix() {
        let tables = LedgerTables::default();
        assert_eq!(tables.groups, "kxed_ledger_groups");
        assert_eq!(tables.accounts, "kxed_ledger_accounts");
        assert_eq!(tables.events, "kxed_ledger_events");
        assert_eq!(tables.transfers, "kxed_ledger_transfers");
        assert_eq!(tables.tombstones, "kxed_ledger_tombstones");
        assert_eq!(
            tables.events_group_seq_index(),
            "kxed_ledger_events_group_seq"
        );
        assert!(tables.validate().is_ok());
    }

    #[test]
    fn with_prefix_normalizes_trailing_underscore() {
        let a = LedgerTables::with_prefix("fin").unwrap();
        let b = LedgerTables::with_prefix("fin_").unwrap();
        assert_eq!(a, b);
        assert_eq!(a.groups, "fin_ledger_groups");
        assert_eq!(a.accounts, "fin_ledger_accounts");
        assert_eq!(a.events, "fin_ledger_events");
        assert_eq!(a.transfers, "fin_ledger_transfers");
        assert_eq!(a.tombstones, "fin_ledger_tombstones");
        assert_eq!(
            a.events_group_seq_index(),
            "idx_fin_ledger_events_group_seq"
        );
    }

    #[test]
    fn rejects_empty_invalid_overlong_and_duplicate_names() {
        assert_eq!(
            LedgerTables::with_prefix(""),
            Err(LedgerTablesError::EmptyPrefix)
        );
        assert!(matches!(
            LedgerTables::with_prefix("1bad"),
            Err(LedgerTablesError::InvalidIdentifier { .. })
        ));
        assert!(matches!(
            LedgerTables::with_prefix("bad-name"),
            Err(LedgerTablesError::InvalidIdentifier { .. })
        ));
        assert!(matches!(
            LedgerTables::new("g", "a", "e", "e", "tb"),
            Err(LedgerTablesError::DuplicateTableName { name }) if name == "e"
        ));
        let max_len = "e".repeat(MAX_SQL_IDENTIFIER_LEN);
        let tables = LedgerTables::new("g", "a", max_len, "tr", "tb").unwrap();
        let idx = tables.events_group_seq_index();
        assert!(idx.len() <= MAX_SQL_IDENTIFIER_LEN);
        assert!(is_valid_sql_identifier(&idx));
    }
}
