use std::collections::HashSet;

/// SQL 表名最大长度（兼容 PostgreSQL `NAMEDATALEN - 1 = 63` 与 MySQL 64 字符上限）。
pub const MAX_TABLE_NAME_LEN: usize = 63;

/// 表名或表前缀校验失败。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum TableNameError {
    /// 表名或前缀为空。
    #[error("table name or prefix must not be empty")]
    Empty,
    /// 表名或前缀超过最大长度限制。
    #[error("table name or prefix `{value}` exceeds max length {max}")]
    TooLong { value: String, max: usize },
    /// 首字符不是 ASCII 字母或下划线。
    #[error("table name or prefix `{value}` must start with an ASCII letter or `_`")]
    InvalidStart { value: String },
    /// 包含非法字符（仅允许 ASCII 字母、数字与下划线）。
    #[error(
        "table name or prefix `{value}` contains invalid character (allowed: ASCII letters, digits, `_`)"
    )]
    InvalidCharacter { value: String },
    /// 同一组件下的多张表配置了相同的表名（按 ASCII 大小写不敏感比对）。
    #[error("duplicate table name `{name}`")]
    Duplicate { name: String },
}

/// 校验单个 SQL 表名，规则：`^[a-zA-Z_][a-zA-Z0-9_]{0,62}$`。
pub fn validate_table_name(name: &str) -> Result<(), TableNameError> {
    if name.is_empty() {
        return Err(TableNameError::Empty);
    }
    if name.len() > MAX_TABLE_NAME_LEN {
        return Err(TableNameError::TooLong {
            value: name.to_owned(),
            max: MAX_TABLE_NAME_LEN,
        });
    }
    let bytes = name.as_bytes();
    if !(bytes[0].is_ascii_alphabetic() || bytes[0] == b'_') {
        return Err(TableNameError::InvalidStart {
            value: name.to_owned(),
        });
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
    {
        return Err(TableNameError::InvalidCharacter {
            value: name.to_owned(),
        });
    }
    Ok(())
}

/// 校验 SQL 表名前缀，规则与表名一致：`^[a-zA-Z_][a-zA-Z0-9_]{0,62}$`。
pub fn validate_table_prefix(prefix: &str) -> Result<(), TableNameError> {
    validate_table_name(prefix)
}

/// 校验多张表名均合法且互不重复（按 ASCII 大小写不敏感比对）。
pub fn validate_distinct_table_names(names: &[&str]) -> Result<(), TableNameError> {
    let mut seen = HashSet::with_capacity(names.len());
    for &name in names {
        validate_table_name(name)?;
        if !seen.insert(name.to_ascii_lowercase()) {
            return Err(TableNameError::Duplicate {
                name: name.to_owned(),
            });
        }
    }
    Ok(())
}

/// 按前缀与后缀拼接完整表名，并校验前缀与结果表名均合法。
///
/// 若 `prefix` 已以 `_` 结尾则直接拼接，否则在中间补一个 `_`。
pub fn prefixed_table_name(prefix: &str, suffix: &str) -> Result<String, TableNameError> {
    validate_table_prefix(prefix)?;
    let full = if prefix.ends_with('_') {
        format!("{prefix}{suffix}")
    } else {
        format!("{prefix}_{suffix}")
    };
    validate_table_name(&full)?;
    Ok(full)
}

/// 基于表名与索引后缀派生合法的索引名（长度严格不超过 [`MAX_TABLE_NAME_LEN`]）。
pub fn derived_index_name(table: &str, suffix: &str) -> String {
    let candidate = format!("idx_{table}_{suffix}");
    if candidate.len() <= MAX_TABLE_NAME_LEN {
        return candidate;
    }
    let hash = blake3::hash(format!("{table}:{suffix}").as_bytes()).to_hex();
    let short_hash = &hash[..8];
    let reserved = 4 + 1 + suffix.len() + 1 + short_hash.len();
    if reserved < MAX_TABLE_NAME_LEN {
        let keep = MAX_TABLE_NAME_LEN - reserved;
        format!(
            "idx_{}_{suffix}_{short_hash}",
            &table[..keep.min(table.len())]
        )
    } else {
        format!("idx_{short_hash}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_valid_table_names() {
        assert!(validate_table_name("kxed_session_records").is_ok());
        assert!(validate_table_name("_internal_1").is_ok());
        assert!(validate_table_name("A").is_ok());
        assert!(validate_table_name(&"a".repeat(MAX_TABLE_NAME_LEN)).is_ok());
    }

    #[test]
    fn rejects_invalid_table_names() {
        assert_eq!(validate_table_name(""), Err(TableNameError::Empty));
        assert!(matches!(
            validate_table_name(&"a".repeat(MAX_TABLE_NAME_LEN + 1)),
            Err(TableNameError::TooLong { max: 63, .. })
        ));
        assert!(matches!(
            validate_table_name("1abc"),
            Err(TableNameError::InvalidStart { .. })
        ));
        assert!(matches!(
            validate_table_name("my-table"),
            Err(TableNameError::InvalidCharacter { .. })
        ));
        assert!(matches!(
            validate_table_name("foo; DROP TABLE x"),
            Err(TableNameError::InvalidCharacter { .. })
        ));
        assert!(matches!(
            validate_table_name("public.users"),
            Err(TableNameError::InvalidCharacter { .. })
        ));
    }

    #[test]
    fn validate_prefix_and_compose() {
        assert!(validate_table_prefix("myapp").is_ok());
        assert!(validate_table_prefix("myapp_").is_ok());
        assert_eq!(validate_table_prefix(""), Err(TableNameError::Empty));

        assert_eq!(
            prefixed_table_name("myapp", "session_records").unwrap(),
            "myapp_session_records"
        );
        assert_eq!(
            prefixed_table_name("myapp_", "session_records").unwrap(),
            "myapp_session_records"
        );
        let long_prefix = "p".repeat(55);
        assert!(matches!(
            prefixed_table_name(&long_prefix, "session_records"),
            Err(TableNameError::TooLong { max: 63, .. })
        ));
    }

    #[test]
    fn rejects_duplicate_table_names_case_insensitively() {
        assert!(validate_distinct_table_names(&["t_a", "t_b", "t_c"]).is_ok());
        assert_eq!(
            validate_distinct_table_names(&["t_a", "t_a"]),
            Err(TableNameError::Duplicate {
                name: "t_a".to_owned(),
            })
        );
        assert_eq!(
            validate_distinct_table_names(&["t_a", "T_A"]),
            Err(TableNameError::Duplicate {
                name: "T_A".to_owned(),
            })
        );
        assert_eq!(
            validate_distinct_table_names(&["t_a", "bad-name"]),
            Err(TableNameError::InvalidCharacter {
                value: "bad-name".to_owned(),
            })
        );
    }

    #[test]
    fn derived_index_name_stays_within_max_len() {
        assert_eq!(
            derived_index_name("myapp_session_records", "expiry"),
            "idx_myapp_session_records_expiry"
        );
        let long_table = "t".repeat(MAX_TABLE_NAME_LEN);
        let idx = derived_index_name(&long_table, "created_at_status");
        assert!(idx.len() <= MAX_TABLE_NAME_LEN, "{idx}");
        assert!(validate_table_name(&idx).is_ok(), "{idx}");
    }
}
