//! 有状态认证 SQL 表名配置与标识符校验。

pub(crate) use crate::sql_identifier::{MAX_SQL_IDENTIFIER_LEN, is_valid_sql_identifier};
use sea_orm::sea_query::Alias;
use std::collections::HashSet;

pub const DEFAULT_SUBJECTS_TABLE: &str = "kxed_auth_subjects";
pub const DEFAULT_RECORDS_TABLE: &str = "kxed_auth_records";

const DEFAULT_RECORD_ACCOUNT_INDEX: &str = "kxed_auth_record_account";
const DEFAULT_RECORD_EXPIRY_INDEX: &str = "kxed_auth_record_expiry";
const DEFAULT_RECORD_SINGLE_DEVICE_INDEX: &str = "uk_kxed_auth_records_single_device";

/// [`AuthTables`] 校验错误。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AuthTablesError {
    #[error("auth table prefix must not be empty")]
    EmptyPrefix,
    #[error(
        "invalid SQL table identifier for `{field}`: {value:?} (must match ^[a-zA-Z_][a-zA-Z0-9_]{{0,62}}$)"
    )]
    InvalidIdentifier { field: &'static str, value: String },
    #[error("duplicate auth table name: {name:?} (subjects and records must be distinct)")]
    DuplicateTableName { name: String },
}

/// `SqlAuthStore` 使用的 2 张表名配置；默认使用 `kxed_auth_subjects` 与 `kxed_auth_records`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthTables {
    pub subjects: String,
    pub records: String,
}

impl Default for AuthTables {
    fn default() -> Self {
        Self {
            subjects: DEFAULT_SUBJECTS_TABLE.to_owned(),
            records: DEFAULT_RECORDS_TABLE.to_owned(),
        }
    }
}

impl AuthTables {
    /// 显式指定 2 张表名；严格校验每张表名符合 `^[a-zA-Z_][a-zA-Z0-9_]{0,62}$` 且互不重复。
    pub fn new(
        subjects: impl Into<String>,
        records: impl Into<String>,
    ) -> Result<Self, AuthTablesError> {
        let tables = Self {
            subjects: subjects.into(),
            records: records.into(),
        };
        tables.validate()?;
        Ok(tables)
    }

    /// 按统一前缀生成 2 张表名（如 `"app"` 或 `"app_"` -> `app_auth_subjects` / `app_auth_records`）。
    pub fn with_prefix(prefix: &str) -> Result<Self, AuthTablesError> {
        if prefix.is_empty() {
            return Err(AuthTablesError::EmptyPrefix);
        }
        let sep = if prefix.ends_with('_') { "" } else { "_" };
        Self::new(
            format!("{prefix}{sep}auth_subjects"),
            format!("{prefix}{sep}auth_records"),
        )
    }

    /// 校验当前配置中的表名均合法且互不重复。
    pub fn validate(&self) -> Result<(), AuthTablesError> {
        let entries = [("subjects", &self.subjects), ("records", &self.records)];
        let mut seen = HashSet::with_capacity(entries.len());
        for (field, value) in entries {
            if !is_valid_sql_identifier(value) {
                return Err(AuthTablesError::InvalidIdentifier {
                    field,
                    value: value.clone(),
                });
            }
            if !seen.insert(value.as_str()) {
                return Err(AuthTablesError::DuplicateTableName {
                    name: value.clone(),
                });
            }
        }
        Ok(())
    }

    pub(super) fn subjects_iden(&self) -> Alias {
        Alias::new(&self.subjects)
    }

    pub(super) fn records_iden(&self) -> Alias {
        Alias::new(&self.records)
    }

    pub(super) fn account_index(&self) -> String {
        if self.records == DEFAULT_RECORDS_TABLE {
            DEFAULT_RECORD_ACCOUNT_INDEX.to_owned()
        } else {
            bounded_index_name(&self.records, "account")
        }
    }

    pub(super) fn expiry_index(&self) -> String {
        if self.records == DEFAULT_RECORDS_TABLE {
            DEFAULT_RECORD_EXPIRY_INDEX.to_owned()
        } else {
            bounded_index_name(&self.records, "expiry")
        }
    }

    pub(super) fn single_device_index(&self) -> String {
        if self.records == DEFAULT_RECORDS_TABLE {
            DEFAULT_RECORD_SINGLE_DEVICE_INDEX.to_owned()
        } else {
            bounded_unique_index_name(&self.records, "single_dev")
        }
    }
}

fn bounded_index_name(table: &str, suffix: &str) -> String {
    bounded_named_index("idx", table, suffix)
}

fn bounded_unique_index_name(table: &str, suffix: &str) -> String {
    bounded_named_index("uk", table, suffix)
}

fn bounded_named_index(prefix: &str, table: &str, suffix: &str) -> String {
    let full = format!("{prefix}_{table}_{suffix}");
    if full.len() <= MAX_SQL_IDENTIFIER_LEN {
        return full;
    }
    let tag = fnv1a_hex(full.as_bytes());
    let overhead = prefix.len() + 1 + 1 + tag.len() + 1 + suffix.len();
    let keep = MAX_SQL_IDENTIFIER_LEN.saturating_sub(overhead);
    format!(
        "{prefix}_{}_{}_{}",
        &table[..keep.min(table.len())],
        tag,
        suffix
    )
}

fn fnv1a_hex(bytes: &[u8]) -> String {
    let mut hash: u32 = 0x811c_9dc5;
    for &b in bytes {
        hash ^= u32::from(b);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    format!("{hash:08x}")
}

#[cfg(test)]
mod tests {
    use super::{AuthTables, AuthTablesError, MAX_SQL_IDENTIFIER_LEN, is_valid_sql_identifier};

    #[test]
    fn default_uses_kxed_prefix() {
        let tables = AuthTables::default();
        assert_eq!(tables.subjects, "kxed_auth_subjects");
        assert_eq!(tables.records, "kxed_auth_records");
        assert_eq!(tables.account_index(), "kxed_auth_record_account");
        assert_eq!(tables.expiry_index(), "kxed_auth_record_expiry");
        assert!(tables.validate().is_ok());
    }

    #[test]
    fn with_prefix_normalizes_trailing_underscore() {
        let a = AuthTables::with_prefix("app").unwrap();
        let b = AuthTables::with_prefix("app_").unwrap();
        assert_eq!(a, b);
        assert_eq!(a.subjects, "app_auth_subjects");
        assert_eq!(a.records, "app_auth_records");
        assert_eq!(a.account_index(), "idx_app_auth_records_account");
        assert_eq!(a.expiry_index(), "idx_app_auth_records_expiry");
    }

    #[test]
    fn rejects_empty_invalid_overlong_and_duplicate_names() {
        assert_eq!(
            AuthTables::with_prefix(""),
            Err(AuthTablesError::EmptyPrefix)
        );
        assert!(matches!(
            AuthTables::with_prefix("1bad"),
            Err(AuthTablesError::InvalidIdentifier { .. })
        ));
        assert!(matches!(
            AuthTables::with_prefix("bad-prefix"),
            Err(AuthTablesError::InvalidIdentifier { .. })
        ));
        assert!(matches!(
            AuthTables::new("dup_table", "dup_table"),
            Err(AuthTablesError::DuplicateTableName { name }) if name == "dup_table"
        ));
        let too_long = "a".repeat(MAX_SQL_IDENTIFIER_LEN + 1);
        assert!(!is_valid_sql_identifier(&too_long));
        let max_len = "a".repeat(MAX_SQL_IDENTIFIER_LEN);
        let tables = AuthTables::new("sub_ok", max_len).unwrap();
        assert!(tables.account_index().len() <= MAX_SQL_IDENTIFIER_LEN);
        assert!(tables.expiry_index().len() <= MAX_SQL_IDENTIFIER_LEN);
        assert!(is_valid_sql_identifier(&tables.account_index()));
        assert!(is_valid_sql_identifier(&tables.expiry_index()));
    }
}
