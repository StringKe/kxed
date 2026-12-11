//! 审计日志表名配置、严格标识符校验与派生的索引/触发器命名。

use sea_orm::sea_query::Alias;
use sea_orm::DbErr;
use std::fmt;

/// 默认审计日志表名。
pub const DEFAULT_AUDIT_LOG_TABLE: &str = "kxed_audit_log";

/// SQL 标识符最大长度（PostgreSQL / MySQL 通用安全上限 63 字节）。
pub const MAX_SQL_IDENTIFIER_LEN: usize = 63;

/// [`AuditTables`] 校验错误。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuditTablesError {
    EmptyPrefix,
    InvalidIdentifier { field: &'static str, value: String },
}

impl fmt::Display for AuditTablesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyPrefix => f.write_str("audit table prefix must not be empty"),
            Self::InvalidIdentifier { field, value } => write!(
                f,
                "invalid SQL table identifier for `{field}`: {value:?} (must match ^[a-zA-Z_][a-zA-Z0-9_]{{0,62}}$)"
            ),
        }
    }
}

impl std::error::Error for AuditTablesError {}

impl From<AuditTablesError> for DbErr {
    fn from(error: AuditTablesError) -> Self {
        DbErr::Custom(error.to_string())
    }
}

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

/// 审计日志表名配置；[`Default`] 为 `kxed_audit_log`，索引与只追加触发器名随表名派生。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditTables {
    pub audit_log: String,
}

impl Default for AuditTables {
    fn default() -> Self {
        Self {
            audit_log: DEFAULT_AUDIT_LOG_TABLE.to_owned(),
        }
    }
}

impl AuditTables {
    /// 显式指定审计日志表名，严格校验符合 `^[a-zA-Z_][a-zA-Z0-9_]{0,62}$`。
    pub fn new(audit_log: impl Into<String>) -> Result<Self, AuditTablesError> {
        let tables = Self {
            audit_log: audit_log.into(),
        };
        tables.validate()?;
        Ok(tables)
    }

    /// 按统一前缀生成审计日志表名（如 `"app"` 或 `"app_"` -> `app_audit_log`）。
    pub fn with_prefix(prefix: &str) -> Result<Self, AuditTablesError> {
        if prefix.is_empty() {
            return Err(AuditTablesError::EmptyPrefix);
        }
        let sep = if prefix.ends_with('_') { "" } else { "_" };
        Self::new(format!("{prefix}{sep}audit_log"))
    }

    /// 校验表名是否合法。
    pub fn validate(&self) -> Result<(), AuditTablesError> {
        if !is_valid_sql_identifier(&self.audit_log) {
            return Err(AuditTablesError::InvalidIdentifier {
                field: "audit_log",
                value: self.audit_log.clone(),
            });
        }
        Ok(())
    }

    pub(crate) fn audit_log_iden(&self) -> Alias {
        Alias::new(&self.audit_log)
    }

    /// 派生的主体查询索引名（默认 `kxed_audit_log_subject`）。
    pub fn subject_index(&self) -> String {
        bounded_derived_name(&self.audit_log, "subject")
    }

    /// 派生的按时间倒序分页索引名（默认 `kxed_audit_log_created_at_id`）。
    pub fn created_at_id_index(&self) -> String {
        bounded_derived_name(&self.audit_log, "created_at_id")
    }

    /// 派生的按操作人倒序分页索引名（默认 `kxed_audit_log_actor_created_at_id`）。
    pub fn actor_created_at_id_index(&self) -> String {
        bounded_derived_name(&self.audit_log, "actor_created_at_id")
    }

    /// 派生的禁止 UPDATE 触发器名（默认 `kxed_audit_log_no_update`）。
    pub fn no_update_trigger(&self) -> String {
        bounded_derived_name(&self.audit_log, "no_update")
    }

    /// 派生的禁止 DELETE 触发器名（默认 `kxed_audit_log_no_delete`）。
    pub fn no_delete_trigger(&self) -> String {
        bounded_derived_name(&self.audit_log, "no_delete")
    }

    /// 派生的禁止 TRUNCATE 触发器名（默认 `kxed_audit_log_no_truncate`）。
    pub fn no_truncate_trigger(&self) -> String {
        bounded_derived_name(&self.audit_log, "no_truncate")
    }

    /// 派生的 PostgreSQL 拒绝函数名（默认 `kxed_audit_log_reject`）。
    pub fn reject_function(&self) -> String {
        bounded_derived_name(&self.audit_log, "reject")
    }

    #[cfg_attr(not(any(feature = "seaorm-migration", test)), allow(dead_code))]
    pub(crate) fn append_only_message(&self) -> String {
        format!("{} is append-only", self.audit_log)
    }
}

/// 生成不超过 63 字节的合法 SQL 标识符：`{table}_{suffix}`；超长时截断表名并附 8 位确定性哈希防碰撞。
fn bounded_derived_name(table: &str, suffix: &str) -> String {
    let full = format!("{table}_{suffix}");
    if full.len() <= MAX_SQL_IDENTIFIER_LEN {
        return full;
    }
    let tag = format!("{:08x}", fnv1a_32(full.as_bytes()));
    let overhead = 1 + tag.len() + 1 + suffix.len();
    let keep = MAX_SQL_IDENTIFIER_LEN.saturating_sub(overhead);
    let prefix = &table[..keep.min(table.len())];
    format!("{prefix}_{tag}_{suffix}")
}

fn fnv1a_32(bytes: &[u8]) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for &byte in bytes {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_names_match_legacy_identifiers() {
        let tables = AuditTables::default();
        assert_eq!(tables.audit_log, "kxed_audit_log");
        assert_eq!(tables.subject_index(), "kxed_audit_log_subject");
        assert_eq!(tables.created_at_id_index(), "kxed_audit_log_created_at_id");
        assert_eq!(
            tables.actor_created_at_id_index(),
            "kxed_audit_log_actor_created_at_id"
        );
        assert_eq!(tables.no_update_trigger(), "kxed_audit_log_no_update");
        assert_eq!(tables.no_delete_trigger(), "kxed_audit_log_no_delete");
        assert_eq!(tables.no_truncate_trigger(), "kxed_audit_log_no_truncate");
        assert_eq!(tables.reject_function(), "kxed_audit_log_reject");
        assert!(tables.validate().is_ok());
    }

    #[test]
    fn prefix_and_validation_enforce_sql_identifier_rules() {
        assert_eq!(
            AuditTables::with_prefix("app").unwrap().audit_log,
            "app_audit_log"
        );
        assert_eq!(
            AuditTables::with_prefix("app_").unwrap().audit_log,
            "app_audit_log"
        );
        assert_eq!(
            AuditTables::with_prefix(""),
            Err(AuditTablesError::EmptyPrefix)
        );
        for bad in [
            "",
            "1bad",
            "bad-name",
            "bad;drop",
            "bad name",
            &"a".repeat(64),
        ] {
            assert!(
                matches!(
                    AuditTables::new(bad),
                    Err(AuditTablesError::InvalidIdentifier { .. })
                ),
                "expected invalid identifier for {bad:?}"
            );
        }
    }

    #[test]
    fn long_table_name_derives_bounded_valid_identifiers() {
        let long = "a".repeat(63);
        let tables = AuditTables::new(long).unwrap();
        for derived in [
            tables.subject_index(),
            tables.created_at_id_index(),
            tables.actor_created_at_id_index(),
            tables.no_update_trigger(),
            tables.no_delete_trigger(),
            tables.no_truncate_trigger(),
            tables.reject_function(),
        ] {
            assert!(derived.len() <= MAX_SQL_IDENTIFIER_LEN, "{derived}");
            assert!(is_valid_sql_identifier(&derived), "{derived}");
        }
    }
}
