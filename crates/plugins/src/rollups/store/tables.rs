//! `rollups` 账本表名配置与 SQL 标识符校验。

use super::{MARKS_TABLE_SUFFIX, WINDOWS_TABLE_SUFFIX};
use crate::rollups::config::DEFAULT_TABLE_PREFIX;
use crate::rollups::error::RollupError;

/// SQL 标识符最大长度（PostgreSQL/MySQL 通用安全上限 63 字节）。
pub const MAX_SQL_IDENTIFIER_LEN: usize = 63;

/// 严格校验 SQL 标识符：`^[a-zA-Z_][a-zA-Z0-9_]{0,62}$`。
pub fn is_valid_sql_identifier(name: &str) -> bool {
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

/// 生成不超过 63 字节的合法 SQL 索引名：`idx_{table}_{suffix}`，超长时截断表名并附 8 位哈希防冲突。
pub(crate) fn bounded_index_name(table: &str, suffix: &str) -> String {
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

/// `RollupStore` 使用的两张账本表名配置；`Default` 保留 `kxed_rollup_windows` 与 `kxed_rollup_marks`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RollupTables {
    pub windows: String,
    pub marks: String,
}

impl Default for RollupTables {
    fn default() -> Self {
        Self {
            windows: format!("{DEFAULT_TABLE_PREFIX}{WINDOWS_TABLE_SUFFIX}"),
            marks: format!("{DEFAULT_TABLE_PREFIX}{MARKS_TABLE_SUFFIX}"),
        }
    }
}

impl RollupTables {
    /// 显式指定两张账本表名；严格校验每张表名符合 `^[a-zA-Z_][a-zA-Z0-9_]{0,62}$` 且互不重复。
    pub fn new(
        windows: impl Into<String>,
        marks: impl Into<String>,
    ) -> Result<Self, RollupError> {
        let tables = Self {
            windows: windows.into(),
            marks: marks.into(),
        };
        tables.validate()?;
        Ok(tables)
    }

    /// 按统一前缀生成两张账本表名（如 `"app"` 或 `"app_"` -> `app_rollup_windows` / `app_rollup_marks`；空串 `""` -> `rollup_windows` / `rollup_marks`）。
    pub fn with_prefix(prefix: &str) -> Result<Self, RollupError> {
        if prefix.is_empty() {
            return Self::new(WINDOWS_TABLE_SUFFIX, MARKS_TABLE_SUFFIX);
        }
        let sep = if prefix.ends_with('_') { "" } else { "_" };
        Self::new(
            format!("{prefix}{sep}{WINDOWS_TABLE_SUFFIX}"),
            format!("{prefix}{sep}{MARKS_TABLE_SUFFIX}"),
        )
    }

    /// 校验两张账本表名均为合法 SQL 标识符且互不重复。
    pub fn validate(&self) -> Result<(), RollupError> {
        for (field, value) in [("windows", &self.windows), ("marks", &self.marks)] {
            if !is_valid_sql_identifier(value) {
                return Err(RollupError::invalid(format!(
                    "invalid SQL table identifier for `{field}`: {value:?} (must match ^[a-zA-Z_][a-zA-Z0-9_]{{0,62}}$)"
                )));
            }
        }
        if self.windows == self.marks {
            return Err(RollupError::invalid(format!(
                "duplicate rollup table name: {:?} (windows and marks must be distinct)",
                self.windows
            )));
        }
        Ok(())
    }

    /// 派生 `marks(rollup, created_at)` 索引名。
    pub fn marks_rollup_created_index(&self) -> String {
        bounded_index_name(&self.marks, "rollup_created")
    }

    /// 派生 `marks(created_at)` 索引名。
    pub fn marks_created_index(&self) -> String {
        bounded_index_name(&self.marks, "created")
    }

    pub(crate) fn lock_namespace(&self) -> String {
        format!("{}:", self.windows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rollup_tables_validates_default_prefix_and_uniqueness() {
        let def = RollupTables::default();
        assert_eq!(def.windows, "kxed_rollup_windows");
        assert_eq!(def.marks, "kxed_rollup_marks");
        assert_eq!(
            def.marks_rollup_created_index(),
            "idx_kxed_rollup_marks_rollup_created"
        );
        assert_eq!(def.marks_created_index(), "idx_kxed_rollup_marks_created");

        let p1 = RollupTables::with_prefix("app").unwrap();
        let p2 = RollupTables::with_prefix("app_").unwrap();
        assert_eq!(p1, p2);
        assert_eq!(p1.windows, "app_rollup_windows");
        assert_eq!(p1.marks, "app_rollup_marks");

        let empty = RollupTables::with_prefix("").unwrap();
        assert_eq!(empty.windows, "rollup_windows");
        assert_eq!(empty.marks, "rollup_marks");

        assert!(RollupTables::with_prefix("1bad").is_err());
        assert!(RollupTables::with_prefix("bad-name").is_err());
        assert!(RollupTables::new("same_table", "same_table").is_err());
        assert!(RollupTables::new("a".repeat(64), "valid_marks").is_err());

        let long = RollupTables::new("a".repeat(63), "b".repeat(63)).unwrap();
        let idx1 = long.marks_rollup_created_index();
        let idx2 = long.marks_created_index();
        assert!(idx1.len() <= MAX_SQL_IDENTIFIER_LEN, "{idx1}");
        assert!(idx2.len() <= MAX_SQL_IDENTIFIER_LEN, "{idx2}");
        assert!(is_valid_sql_identifier(&idx1), "{idx1}");
        assert!(is_valid_sql_identifier(&idx2), "{idx2}");
        assert_ne!(idx1, idx2);
    }
}
