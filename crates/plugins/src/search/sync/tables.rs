//! `search::sync` 表名配置、SQL 标识符校验与索引名派生。

use super::sql::{DEAD_LETTER, OUTBOX, PROGRESS};
use crate::search::SearchError;
use std::collections::HashSet;

/// SQL 标识符最大长度（PostgreSQL/MySQL 通用安全上限 63 字节）。
pub const MAX_SQL_IDENTIFIER_LEN: usize = 63;

pub const OUTBOX_TABLE_SUFFIX: &str = "search_outbox";
pub const DEAD_LETTER_TABLE_SUFFIX: &str = "search_dead_letter";
pub const PROGRESS_TABLE_SUFFIX: &str = "search_import_progress";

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

/// 生成不超过 63 字节的合法 SQL 索引名：`{table}_{suffix}`，超长时截断表名并附 8 位 FNV-1a 哈希防冲突。
pub(crate) fn bounded_index_name(table: &str, suffix: &str) -> String {
    let full = format!("{table}_{suffix}");
    if full.len() <= MAX_SQL_IDENTIFIER_LEN {
        return full;
    }
    let tag = fnv1a_hex8(full.as_bytes());
    let overhead = 1 + tag.len() + 1 + suffix.len();
    let keep = MAX_SQL_IDENTIFIER_LEN.saturating_sub(overhead);
    format!("{}_{}_{}", &table[..keep.min(table.len())], tag, suffix)
}

fn fnv1a_hex8(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{:08x}", (hash >> 32) ^ (hash & 0xffff_ffff))
}

/// `SqlSearchSyncStore` 使用的三张表名配置；`Default` 保留 `kxed_search_outbox`、`kxed_search_dead_letter`、`kxed_search_import_progress`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchSyncTables {
    pub outbox: String,
    pub dead_letter: String,
    pub progress: String,
}

impl Default for SearchSyncTables {
    fn default() -> Self {
        Self {
            outbox: OUTBOX.to_owned(),
            dead_letter: DEAD_LETTER.to_owned(),
            progress: PROGRESS.to_owned(),
        }
    }
}

impl SearchSyncTables {
    /// 显式指定三张同步表名；严格校验每张表名符合 `^[a-zA-Z_][a-zA-Z0-9_]{0,62}$` 且互不重复。
    pub fn new(
        outbox: impl Into<String>,
        dead_letter: impl Into<String>,
        progress: impl Into<String>,
    ) -> Result<Self, SearchError> {
        let tables = Self {
            outbox: outbox.into(),
            dead_letter: dead_letter.into(),
            progress: progress.into(),
        };
        tables.validate()?;
        Ok(tables)
    }

    /// 按统一前缀生成三张同步表名（如 `"app"` 或 `"app_"` -> `app_search_outbox` / `app_search_dead_letter` / `app_search_import_progress`）。
    pub fn with_prefix(prefix: &str) -> Result<Self, SearchError> {
        if prefix.is_empty() {
            return Err(SearchError::invalid(
                "search sync table prefix must not be empty",
            ));
        }
        let sep = if prefix.ends_with('_') { "" } else { "_" };
        Self::new(
            format!("{prefix}{sep}{OUTBOX_TABLE_SUFFIX}"),
            format!("{prefix}{sep}{DEAD_LETTER_TABLE_SUFFIX}"),
            format!("{prefix}{sep}{PROGRESS_TABLE_SUFFIX}"),
        )
    }

    /// 校验三张表名均为合法 SQL 标识符且互不重复。
    pub fn validate(&self) -> Result<(), SearchError> {
        let entries = [
            ("outbox", &self.outbox),
            ("dead_letter", &self.dead_letter),
            ("progress", &self.progress),
        ];
        let mut seen = HashSet::with_capacity(entries.len());
        for (field, value) in entries {
            if !is_valid_sql_identifier(value) {
                return Err(SearchError::invalid(format!(
                    "invalid SQL table identifier for `{field}`: {value:?} (must match ^[a-zA-Z_][a-zA-Z0-9_]{{0,62}}$)"
                )));
            }
            if !seen.insert(value.as_str()) {
                return Err(SearchError::invalid(format!(
                    "duplicate search sync table name: {value:?} (all 3 tables must be distinct)"
                )));
            }
        }
        Ok(())
    }

    pub fn outbox_claim_index(&self) -> String {
        bounded_index_name(&self.outbox, "claim")
    }

    pub fn outbox_key_index(&self) -> String {
        bounded_index_name(&self.outbox, "key")
    }

    pub fn outbox_owner_index(&self) -> String {
        bounded_index_name(&self.outbox, "owner")
    }

    pub fn dead_letter_index_name(&self) -> String {
        bounded_index_name(&self.dead_letter, "index")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_sync_tables_validates_default_prefix_uniqueness_and_index_bounds() {
        let def = SearchSyncTables::default();
        assert_eq!(def.outbox, "kxed_search_outbox");
        assert_eq!(def.dead_letter, "kxed_search_dead_letter");
        assert_eq!(def.progress, "kxed_search_import_progress");
        assert_eq!(def.outbox_claim_index(), "kxed_search_outbox_claim");
        assert_eq!(def.outbox_key_index(), "kxed_search_outbox_key");
        assert_eq!(def.outbox_owner_index(), "kxed_search_outbox_owner");
        assert_eq!(
            def.dead_letter_index_name(),
            "kxed_search_dead_letter_index"
        );

        let p1 = SearchSyncTables::with_prefix("app").unwrap();
        let p2 = SearchSyncTables::with_prefix("app_").unwrap();
        assert_eq!(p1, p2);
        assert_eq!(p1.outbox, "app_search_outbox");
        assert_eq!(p1.dead_letter, "app_search_dead_letter");
        assert_eq!(p1.progress, "app_search_import_progress");

        assert!(SearchSyncTables::with_prefix("").is_err());
        assert!(SearchSyncTables::with_prefix("1bad").is_err());
        assert!(SearchSyncTables::with_prefix("bad-name").is_err());
        assert!(SearchSyncTables::new("dup", "dup", "prog").is_err());
        assert!(SearchSyncTables::new("a".repeat(64), "b", "c").is_err());

        let long = SearchSyncTables::new("a".repeat(63), "b".repeat(63), "c".repeat(63)).unwrap();
        for idx in [
            long.outbox_claim_index(),
            long.outbox_key_index(),
            long.outbox_owner_index(),
            long.dead_letter_index_name(),
        ] {
            assert!(idx.len() <= MAX_SQL_IDENTIFIER_LEN, "{idx}");
            assert!(is_valid_sql_identifier(&idx), "{idx}");
        }
    }
}
